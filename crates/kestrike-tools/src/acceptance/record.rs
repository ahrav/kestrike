//! The checks of one source, one citation and one class of the acceptance record against a
//! [`Context`] its caller built. Each check returns the refusal of the first rule the value breaks,
//! and a [`Kind::Fault`](crate::hit_gate::Kind::Fault) where a read meets a member that is absent or
//! of a kind the rule cannot read. The checks read decoded values alone.
//!
//! A check writes a value into a sentence through [`repr`] and [`str_of`], which recurse once for
//! each level of the value's nesting, and [`check_citation`] returns a recursive copy of the judge it
//! reads. Each of the three checks therefore needs every value it reads, of the record, the context
//! and `owner`, within [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels, the JSON reader's limit.

use std::borrow::Cow;
use std::collections::BTreeSet;

use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::measurement_frame::{self as mf, EVIDENCE, OWNER, RecordKind, Records};
use crate::python::{equal, iterated, repr, same, str_of, truthy};
use crate::text::{Text, text};

/// The subject a refusal of the acceptance record names.
pub const SUBJECT: &str = "acceptance record";

/// The prefix of a rule refusal that readiness can match to a member of its inputs or index.
pub(crate) const MALFORMED: &str = "malformed ";

/// The five columns of the acceptance record, in the order of the record's top-level `columns`.
pub const COLUMNS: [&str; 5] = [
    "safety",
    "containment",
    "retention",
    "progress",
    "conservation",
];

/// The package verdict each column reads.
pub const VERDICT: [(&str, &str); 5] = [
    ("safety", "safety"),
    ("containment", "containment"),
    ("retention", "retention"),
    ("progress", "progress"),
    ("conservation", "residuals"),
];

/// The evidence kinds each judge produces.
pub const JUDGES: [(&str, &[&str]); 3] = [
    ("obligation", &["model", "simulation", "store"]),
    ("package", &["hardware"]),
    ("comparison", &["hardware"]),
];

/// The evidence kinds `model` and `simulation`, each with the set of catalog jobs whose records
/// supply it. For a `store` obligation source the job rule refuses a record whose job is a `model`
/// job, and the record must also pass the rule over its `property`.
pub const JOBS: [(&str, &[&str]); 2] = [
    ("model", &["quint"]),
    ("simulation", &["workspace", "long-run"]),
];

/// The origin that owns store evidence.
pub const STORE: &str = "store-qualification";

/// The keys every source holds, a set. An `obligation` source holds `records` beside them, and a
/// `model` obligation source `families` too.
pub const SOURCE_KEYS: [&str; 6] = ["origin", "kind", "judge", "evidence", "classes", "columns"];

/// The keys of a class, a set.
pub const CLASS_KEYS: [&str; 6] = ["frame", "cold", "package", "meaning", "evidence", "unrun"];

/// Each origin with the evidence kind it is quoted under, a set. The whole-record check requires a
/// source for each pair, and each origin is a name that [`check_source`] admits.
pub const ORIGINS: [(&str, &str); 7] = [
    ("warm-cycle-histories", "simulation"),
    ("cross-model-invariants", "model"),
    ("history-evidence", "simulation"),
    ("reset-and-reboot-packages", "simulation"),
    ("reset-and-reboot-packages", "hardware"),
    ("volume-loss-separation", "simulation"),
    ("takeover-comparison", "hardware"),
];

/// The Quint case families the source that quotes `cross-model-invariants` binds.
pub const FAMILIES: [&str; 3] = [
    "join-capture-suffix-",
    "join-coverage-preserve-",
    "join-prefix-saturation-",
];

/// The retention terms, each a field of the frame.
pub const TERMS: [&str; 7] = [
    "s_membership",
    "certified_cut",
    "certified_frontier",
    "eligible_exclusions",
    "fault_local_damage",
    "preserved_unaffected_bytes",
    "recent_unprotected_suffix",
];

/// Each column with the set of names it holds.
pub type Table = &'static [(&'static str, &'static [&'static str])];

/// Each column that reads comparison rows, with the set of fields it reads.
pub const ROWS: Table = &[
    ("retention", &TERMS),
    (
        "progress",
        &[
            "first_safe_hit",
            "full_load_readiness",
            "cold_refill",
            "origin_excess",
            "hit_latency",
            "fill_latency",
            "l_data_ratio",
            "candidate_validation",
            "activation_cpu",
        ],
    ),
    ("conservation", &["peak_ram", "engine_charge"]),
];

/// The committed documents the checks read, with their digests and their owners' open items. The
/// caller builds every member.
#[derive(Clone, Debug)]
pub struct Context {
    /// The checked hardware manifest.
    pub document: Value,
    pub manifest_sha256: String,
    /// The measurement frame's records.
    pub records: Records,
    /// The owners' open items in the order first seen. The context's builder holds each item once;
    /// a caller that passes an item twice gets it twice.
    pub open: Vec<Text>,
    /// Each record of the obligation catalog under its id.
    pub catalog: Object,
    /// The Quint manifest.
    pub quint: Value,
    pub catalog_sha256: String,
    pub quint_sha256: String,
    /// The bytes of the sizing worksheet.
    pub sizing: Vec<u8>,
    pub sizing_sha256: String,
    /// The frame's class names, in the frame's order.
    pub classes: &'static [&'static str],
    /// Each column that reads comparison rows with its fields, as [`ROWS`] holds them.
    pub rows: Table,
    /// The verdict kinds of a recovery package.
    pub kinds: &'static [&'static str],
}

/// `need` refuses with `malformed <what>: <message>` where `condition` is false, and builds the
/// message only then.
///
/// # Errors
///
/// A [`Kind::Refused`](crate::hit_gate::Kind::Refused) refusal where `condition` is false.
pub fn need(condition: bool, message: impl FnOnce() -> Text, what: &str) -> Result<(), Refusal> {
    if condition {
        return Ok(());
    }
    Err(Refusal::refused(text!(MALFORMED, what, ": ", message())))
}

pub(super) fn refuse(condition: bool, message: impl FnOnce() -> Text) -> Result<(), Refusal> {
    need(condition, message, SUBJECT)
}

fn refused(message: impl FnOnce() -> Text) -> Result<(), Refusal> {
    refuse(false, message)
}

fn fault(what: &str, key: &Text) -> Refusal {
    Refusal::fault(text!(
        "the acceptance check reads member ",
        key.repr(),
        " of ",
        what,
        ", which is no object or holds no such member"
    ))
}

/// `value[key]` of a decoded value: the member of an object, and a fault where the object lacks the
/// key or the value is no object.
fn member<'v>(value: &'v Value, key: &Text, what: &str) -> Result<&'v Value, Refusal> {
    match value {
        Value::Object(object) => object.get_text(key).ok_or_else(|| fault(what, key)),
        _ => Err(fault(what, key)),
    }
}

pub(super) fn at<'v>(value: &'v Value, key: &str, what: &str) -> Result<&'v Value, Refusal> {
    match value {
        Value::Object(object) => field(object, key, what),
        _ => Err(fault(what, &Text::from(key))),
    }
}

/// The object a lookup with a default reads, and a fault for a value of another kind.
pub(super) fn mapping<'v>(value: &'v Value, what: &str) -> Result<&'v Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(Refusal::fault(text!(
            "the acceptance check looks up a member of ",
            what,
            ", which is no object"
        ))),
    }
}

/// A value a set or the keys of an object can hold: a fault for an array or an object.
pub(super) fn hashable(value: &Value, what: &str) -> Result<(), Refusal> {
    match value {
        Value::Array(_) | Value::Object(_) => Err(Refusal::fault(text!(
            "the acceptance check looks up ",
            what,
            ", an array or an object, in a set"
        ))),
        _ => Ok(()),
    }
}

/// `set_of` returns the members `iterated(value)` yields, and a fault when `iterated(value)` yields
/// `None` or [`hashable`] refuses a member.
fn set_of<'v>(value: &'v Value, what: &str) -> Result<Cow<'v, [Value]>, Refusal> {
    let items = members(value, what)?;
    if let Some(item) = items
        .iter()
        .find(|item| matches!(item, Value::Array(_) | Value::Object(_)))
    {
        hashable(item, &format!("a member of {what}"))?;
    }
    Ok(items)
}

pub(super) fn members<'v>(value: &'v Value, what: &str) -> Result<Cow<'v, [Value]>, Refusal> {
    iterated(value).ok_or_else(|| {
        Refusal::fault(text!(
            "the acceptance check iterates ",
            what,
            ", which is no text, array or object"
        ))
    })
}

fn holds(members: &[Value], value: &Value) -> bool {
    members.iter().any(|item| same(item, value))
}

/// `needle in haystack`: a key of an object, a member of an array by [`same`], or a substring of a
/// text. An array or object needle in an object haystack, a non-text needle in a text haystack, and
/// a haystack of another kind each return a fault; `what` names the haystack.
pub(super) fn search(needle: &Value, haystack: &Value, what: &str) -> Result<bool, Refusal> {
    match (haystack, needle) {
        (Value::Object(_), Value::Array(_) | Value::Object(_)) => Err(Refusal::fault(text!(
            "the acceptance check looks up an array or an object among the keys of ",
            what
        ))),
        (Value::Object(object), Value::String(key)) => Ok(object.get_text(key).is_some()),
        (Value::Object(_), _) => Ok(false),
        (Value::Array(items), _) => Ok(holds(items, needle)),
        (Value::String(text), Value::String(needle)) => Ok(text.contains(needle)),
        (Value::String(_), _) => Err(Refusal::fault(text!(
            "the acceptance check searches the text ",
            what,
            " for a value that is no text"
        ))),
        _ => Err(Refusal::fault(text!(
            "the acceptance check searches ",
            what,
            ", which is no text, array or object"
        ))),
    }
}

fn among_classes(frame_class: &Value, ctx: &Context) -> Result<bool, Refusal> {
    hashable(frame_class, "a class's frame class")?;
    Ok(ctx.classes.iter().any(|&at| is(frame_class, at)))
}

pub(super) fn is(value: &Value, word: &str) -> bool {
    matches!(value, Value::String(text) if *text == word)
}

pub(super) fn word(word: &str) -> Value {
    Value::String(Text::from(word))
}

pub(super) fn listed<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    repr(&Value::Array(words.into_iter().map(word).collect()))
}

pub(super) fn keys_are(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|&key| object.get(key).is_some())
}

fn texts_in(value: &Value, names: &[&str]) -> bool {
    texts_of(value).is_some_and(|items| {
        items
            .iter()
            .all(|item| names.iter().any(|&name| **item == name))
    })
}

/// `texts_of` returns the members of `value` where [`mf::texts`] holds of it, in input order.
fn texts_of(value: &Value) -> Option<Vec<&Text>> {
    match value {
        Value::Array(items) if mf::texts(value) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => Some(text),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

fn field<'v>(object: &'v Object, key: &str, what: &str) -> Result<&'v Value, Refusal> {
    object.get(key).ok_or_else(|| fault(what, &Text::from(key)))
}

fn cold(class: &Object) -> Result<bool, Refusal> {
    field(class, "cold", "the class").map(truthy)
}

/// `check_source` applies the source rules in order and refuses at the first failure. After the
/// common rules pass, a source with a judge other than `obligation` succeeds if its origin is other
/// than `cross-model-invariants`. For an `obligation` source that passes the common rules, `check_source` reads the
/// Quint manifest's `tests` as a set before the records rule, and faults where the manifest holds no
/// `tests`, where they cannot be iterated or where one of them is an array or an object; the rules
/// over that set run for a `model` source alone. Once the records list and the unknown-record check
/// pass, `check_source` visits the ids in order and stops at the first id whose owner, job or
/// store-property rule refuses or faults. For each unclaimed id it visits, `check_source` records
/// `name` as its owner before checking the record. If another source owns the id, `check_source`
/// refuses it. A `model` source reads its records' tests and controls and applies its family rules
/// after the whole loop, so a refusal or fault there leaves every id of the list entered. A refusal
/// at or before the unknown-record check leaves `owner` unchanged, and the entries made stay after
/// a later refusal or fault: `owner` is one map across the calls of a whole check.
pub fn check_source(
    name: &Text,
    source: &Value,
    record: &Object,
    ctx: &Context,
    owner: &mut Object,
) -> Result<(), Refusal> {
    let Value::Object(s) = source else {
        return refused(|| text!("source ", name, " is no object"));
    };
    let mut keys = SOURCE_KEYS.to_vec();
    if s.get("judge").is_some_and(|judge| is(judge, "obligation")) {
        keys.push("records");
        if s.get("kind").is_some_and(|kind| is(kind, "model")) {
            keys.push("families");
        }
    }
    refuse(keys_are(s, &keys), || {
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        text!("source ", name, " keys are not ", listed(sorted))
    })?;
    let held = |key: &str| s.get(key).expect("keys_are holds each key of keys in s");
    let (origin, kind, judge) = (held("origin"), held("kind"), held("judge"));
    let quoted = matches!(origin, Value::String(_)) && OWNER.fullmatch(&str_of(origin));
    refuse(
        quoted && EVIDENCE.iter().any(|&evidence| is(kind, evidence)) && mf::text(held("evidence")),
        || text!("source ", name),
    )?;
    hashable(judge, "the judge of a source")?;
    let produced = JUDGES.iter().find(|&&(at, _)| is(judge, at));
    refuse(
        produced.is_some_and(|&(_, kinds)| kinds.iter().any(|&at| is(kind, at))),
        || {
            text!(
                "source ",
                name,
                ": judge ",
                repr(judge),
                " produces no ",
                str_of(kind),
                " evidence"
            )
        },
    )?;
    let classes = held("classes");
    let credited = match texts_of(classes) {
        Some(classes) => {
            let named = set_of(
                field(record, "classes", "the record")?,
                "the record's classes",
            )?;
            classes
                .into_iter()
                .all(|class| holds(&named, &Value::String(class.clone())))
        }
        None => false,
    };
    refuse(credited, || text!("source ", name, " classes"))?;
    refuse(texts_in(held("columns"), &COLUMNS), || {
        text!("source ", name, " columns")
    })?;
    refuse(!is(kind, "store") || is(origin, STORE), || {
        text!("source ", name, ": store evidence belongs to ", STORE)
    })?;
    if !is(judge, "obligation") {
        return refuse(!is(origin, "cross-model-invariants"), || {
            text!(
                "source ",
                name,
                " quotes cross-model-invariants, whose join records only an obligation source binds"
            )
        });
    }
    obligation(name, s, kind, ctx, owner)?;
    refuse(
        !is(origin, "cross-model-invariants")
            || s.get("families").is_some_and(|families| {
                equal(families, &Value::Array(FAMILIES.map(word).to_vec()))
            }),
        || text!("source ", name, " binds no families ", listed(FAMILIES)),
    )
}

/// `obligation` checks the records of `s` after its keys pass and, where `kind` is `model`, the
/// source's Quint case families.
fn obligation(
    name: &Text,
    s: &Object,
    kind: &Value,
    ctx: &Context,
    owner: &mut Object,
) -> Result<(), Refusal> {
    let cases = set_of(
        at(&ctx.quint, "tests", "the Quint manifest")?,
        "the Quint manifest's tests",
    )?;
    let records = s
        .get("records")
        .expect("keys_are holds records in an obligation source");
    let Some(ids) = texts_of(records) else {
        return refused(|| text!("source ", name, " records are no distinct non-empty list"));
    };
    let Some(found) = ids
        .iter()
        .map(|id| ctx.catalog.get_text(id))
        .collect::<Option<Vec<_>>>()
    else {
        return refused(|| text!("source ", name, " names an unknown record"));
    };
    let model = is(kind, "model");
    let mut entries = Vec::new();
    for (id, entry) in ids.iter().zip(found) {
        match owner.get_text(id) {
            Some(held) if !equal(held, &Value::String(name.clone())) => {
                let held = str_of(held);
                return refused(|| {
                    text!("record ", id, " belongs to sources ", held, " and ", name)
                });
            }
            Some(_) => {}
            None => owner.insert((*id).clone(), Value::String(name.clone())),
        }
        let Value::Object(entry) = entry else {
            return Err(fault("a catalog record", &Text::from("job")));
        };
        let job = field(entry, "job", "a catalog record")?;
        hashable(job, "the job of a catalog record")?;
        let evidence = match JOBS.iter().find(|&&(at, _)| is(kind, at)) {
            Some(&(_, jobs)) => jobs.iter().any(|&at| is(job, at)),
            None => !JOBS
                .iter()
                .filter(|&&(at, _)| at == "model")
                .any(|&(_, jobs)| jobs.iter().any(|&at| is(job, at))),
        };
        refuse(evidence, || {
            text!(
                "record ",
                id,
                " of job ",
                str_of(job),
                " is not ",
                str_of(kind),
                " evidence"
            )
        })?;
        refuse(
            !is(kind, "store")
                || entry
                    .get("property")
                    .map(str_of)
                    .unwrap_or_default()
                    .starts_with(&text!(STORE, " ")),
            || {
                text!(
                    "record ",
                    id,
                    " declares no ",
                    STORE,
                    " property, so it is no store evidence"
                )
            },
        )?;
        if model {
            entries.push(entry);
        }
    }
    if !model {
        return Ok(());
    }
    model_families(name, s, entries, &cases)
}

/// `model_families` reads each record's `tests`, its `controls` and each control's `test` before it
/// tests any of them with [`hashable`], and finishes one record before the next. It then applies
/// the requirement that `families` be a nonempty list of distinct texts, checks that `cases`
/// contains each named case, and checks each family in the source's order. A family walks every
/// Quint case, so a case that is no text faults whatever the cases before it gave.
fn model_families(
    name: &Text,
    s: &Object,
    entries: Vec<&Object>,
    cases: &[Value],
) -> Result<(), Refusal> {
    let mut named: Vec<Value> = Vec::new();
    for entry in entries {
        let tests = members(
            field(entry, "tests", "a catalog record")?,
            "a catalog record's tests",
        )?;
        let controls = members(
            field(entry, "controls", "a catalog record")?,
            "a catalog record's controls",
        )?;
        let mut read: Vec<&Value> = tests.iter().collect();
        for control in controls.iter() {
            read.push(at(control, "test", "a control of a catalog record")?);
        }
        for test in read {
            hashable(test, "a case a catalog record names")?;
            if !holds(&named, test) {
                named.push(test.clone());
            }
        }
    }
    let families = s
        .get("families")
        .expect("keys_are holds families in a model source");
    let Some(families) = texts_of(families) else {
        return refused(|| text!("source ", name, " families are no distinct non-empty list"));
    };
    refuse(named.iter().all(|test| holds(cases, test)), || {
        text!("source ", name, " names a case expected.json lacks")
    })?;
    for family in families {
        let (mut matched, mut covered) = (false, true);
        for case in cases {
            let Value::String(spelled) = case else {
                return Err(Refusal::fault(Text::from(
                    "the acceptance check reads a Quint case that is no text as a family member",
                )));
            };
            if spelled.starts_with(family) {
                matched = true;
                covered = covered && holds(&named, case);
            }
        }
        refuse(matched && covered, || {
            text!(
                "family ",
                family,
                " holds a case no record of source ",
                name,
                " names"
            )
        })?;
    }
    Ok(())
}

/// `check_citation` returns the cited source's judge and the item. A text citation has the form
/// `source:item`, split at the first `:`. After the source's `kind`, `classes` and `columns` and the
/// cold class's retention, the judge decides the rest: an `obligation` source's records hold the
/// item, a `package` citation names the column's package verdict, and any other judge's item is a
/// comparison row `field/stratum` of the class's frame class. A `package` citation needs a class
/// `package` that is not null; whether the manifest gives that package to the class is a rule of
/// [`check_class`]. `check_citation` reads the cited source from `record` and uses the caller's
/// `class` argument; [`check_source`] and [`check_class`] validate them.
pub fn check_citation(
    name: &Text,
    class: &Object,
    kind: &Text,
    column: &Text,
    cite: &Value,
    record: &Object,
    ctx: &Context,
) -> Result<(Value, Text), Refusal> {
    citation(name, class, kind, column, cite, record, ctx)
        .map(|(judge, item)| (judge.clone(), item))
}

/// `citation` applies the rules of [`check_citation`] and borrows the judge from `record`.
fn citation<'r>(
    name: &Text,
    class: &Object,
    kind: &Text,
    column: &Text,
    cite: &Value,
    record: &'r Object,
    ctx: &Context,
) -> Result<(&'r Value, Text), Refusal> {
    let (source, item) = match cite {
        Value::String(cite) => cite.partition(b':'),
        _ => (Text::new(), Text::new()),
    };
    let sources = mapping(
        field(record, "sources", "the record")?,
        "the record's sources",
    )?;
    let s = sources.get_text(&source).filter(|s| **s != Value::Null);
    let Some(s) = s.filter(|_| !item.is_empty()) else {
        return Err(Refusal::refused(text!(
            "malformed acceptance record: class ",
            name,
            " cites ",
            repr(cite),
            ", which names no source and item"
        )));
    };
    let cited = "the cited source";
    let s_kind = at(s, "kind", cited)?;
    refuse(matches!(s_kind, Value::String(at) if at == kind), || {
        text!(
            "class ",
            name,
            " cites ",
            str_of(s_kind),
            " source ",
            source,
            " under ",
            kind,
            ": a column credits only its own evidence kind (P-N-341)"
        )
    })?;
    let classes = at(s, "classes", cited)?;
    refuse(
        search(&Value::String(name.clone()), classes, "a source's classes")?,
        || {
            text!(
                "class ",
                name,
                " cites source ",
                source,
                ", which credits ",
                str_of(classes),
                ": no class inherits another class's receipt"
            )
        },
    )?;
    let columns = at(s, "columns", cited)?;
    refuse(
        search(
            &Value::String(column.clone()),
            columns,
            "a source's columns",
        )?,
        || text!("class ", name, " cites source ", source, " under ", column),
    )?;
    refuse(!(*column == "retention" && cold(class)?), || {
        text!(
            "class ",
            name,
            " cites retention: actual volume loss starts cold and claims no retention of S"
        )
    })?;
    let judge = at(s, "judge", cited)?;
    if is(judge, "obligation") {
        let records = at(s, "records", cited)?;
        refuse(
            search(&Value::String(item.clone()), records, "a source's records")?,
            || {
                text!(
                    "class ",
                    name,
                    " cites ",
                    str_of(cite),
                    ", a record outside source ",
                    source
                )
            },
        )?;
    } else if is(judge, "package") {
        let package = field(class, "package", "the class")?;
        let verdict = VERDICT
            .iter()
            .find(|&&(at, _)| *column == at)
            .map(|&(_, verdict)| verdict);
        let verdict = verdict.ok_or_else(|| {
            Refusal::fault(text!(
                "the acceptance check reads the package verdict of column ",
                column.repr(),
                ", which names none"
            ))
        })?;
        refuse(*package != Value::Null && item == verdict, || {
            text!(
                "class ",
                name,
                " cites ",
                str_of(cite),
                " under ",
                column,
                ": a class reads its own package's ",
                verdict,
                " verdict"
            )
        })?;
    } else {
        comparison(name, class, kind, column, cite, &item, ctx)?;
    }
    Ok((judge, item))
}

/// `comparison` checks the item `field/stratum` of a comparison citation `cite`. It requires a
/// truthy `cold` for `cold_refill`, and `ctx.rows` must list the field under `column`. The class's
/// `frame` is non-null, `comparison.cells[field]` holds the stratum, and the frame class belongs to
/// `comparison.row_classes[field]` where that entry exists, to `ctx.classes` otherwise. The field's
/// stage entry takes precedence over its field entry, and the entry's `evidence` holds `kind`.
fn comparison(
    name: &Text,
    class: &Object,
    kind: &Text,
    column: &Text,
    cite: &Value,
    item: &Text,
    ctx: &Context,
) -> Result<(), Refusal> {
    let (row, stratum) = item.partition(b'/');
    refuse(cold(class)? || row != "cold_refill", || {
        text!(
            "class ",
            name,
            " cites the cold refill, which measures only the actual-volume-loss control"
        )
    })?;
    let read = ctx
        .rows
        .iter()
        .find(|&&(at, _)| *column == at)
        .is_some_and(|&(_, fields)| fields.iter().any(|&at| row == at));
    refuse(read, || {
        text!(
            "class ",
            name,
            " cites ",
            str_of(cite),
            " under ",
            column,
            ", which that row never measures"
        )
    })?;
    let frame_class = field(class, "frame", "the class")?;
    let measured = measured(frame_class, &row, stratum, kind, ctx)?;
    refuse(measured, || {
        text!(
            "class ",
            name,
            " cites ",
            str_of(cite),
            ", which is no ",
            kind,
            " comparison row of its frame class"
        )
    })
}

/// `measured` reads the frame only where `frame_class` is non-null, and stops at the first of its
/// three tests that fails: the strata of the cells, the row classes, and the evidence of the field
/// or stage.
fn measured(
    frame_class: &Value,
    row: &Text,
    stratum: Text,
    kind: &Text,
    ctx: &Context,
) -> Result<bool, Refusal> {
    if *frame_class == Value::Null {
        return Ok(false);
    }
    let frame = ctx.records.get(RecordKind::Frame).document();
    let frame_comparison = at(frame, "comparison", "the frame")?;
    let cells = mapping(
        at(frame_comparison, "cells", "the frame's comparison")?,
        "the comparison's cells",
    )?;
    let held = match cells.get_text(row) {
        Some(strata) => search(&Value::String(stratum), strata, "a row's strata")?,
        None => false,
    };
    if !held {
        return Ok(false);
    }
    let classes = mapping(
        at(frame_comparison, "row_classes", "the frame's comparison")?,
        "the comparison's row classes",
    )?;
    let classed = match classes.get_text(row) {
        Some(classes) => search(frame_class, classes, "a row's classes")?,
        None => among_classes(frame_class, ctx)?,
    };
    if !classed {
        return Ok(false);
    }
    let fields = mapping(at(frame, "fields", "the frame")?, "the frame's fields")?;
    let stages = mapping(at(frame, "stages", "the frame")?, "the frame's stages")?;
    let (entry, holder, held_evidence) = match stages.get_text(row) {
        Some(stage) => (stage, "a frame stage", "a frame stage's evidence"),
        None => (
            fields
                .get_text(row)
                .ok_or_else(|| fault("the frame's fields and stages", row))?,
            "a frame field",
            "a frame field's evidence",
        ),
    };
    let evidence = at(entry, "evidence", holder)?;
    search(&Value::String(kind.clone()), evidence, held_evidence)
}

/// `check_class` requires `class` to hold the keys of [`CLASS_KEYS`] and a text `meaning`. It then
/// checks the frame class and `cold`, the package, the kinds cited or unrun, each citation by the
/// rules of [`check_citation`] with the kinds, their columns and each column's citations in document order,
/// and the retention rows its hardware comparison citations name. Its `cold` passes only as the
/// boolean the frame class's `cold` holds, and as `false` where `frame` is null. After the
/// citations it reads the frame's comparison cells and each retention term's evidence for every
/// class, and refuses on the retention rows only where the class cites a hardware comparison
/// retention row and its cited rows miss a required one. The sources its citations name come from
/// `record`; [`check_source`] validates them.
pub fn check_class(
    name: &Text,
    class: &Value,
    record: &Object,
    ctx: &Context,
) -> Result<(), Refusal> {
    let frame = ctx.records.get(RecordKind::Frame).document();
    let keyed =
        |class: &Object| keys_are(class, &CLASS_KEYS) && class.get("meaning").is_some_and(mf::text);
    let c = match class {
        Value::Object(class) if keyed(class) => class,
        _ => return refused(|| text!("class ", name, " keys")),
    };
    let held = |key: &str| c.get(key).expect("keys_are holds each class key in c");
    let frame_class = held("frame");
    let framed = match frame_class {
        Value::Null => true,
        _ => among_classes(frame_class, ctx)?,
    };
    refuse(framed, || {
        text!("class ", name, " frame class ", repr(frame_class))
    })?;
    let frame_cold = match frame_class {
        Value::String(frame_class) => {
            let classes = at(frame, "classes", "the frame")?;
            let entry = member(classes, frame_class, "the frame's classes")?;
            match at(entry, "cold", "a frame class")? {
                Value::Bool(cold) => *cold,
                _ => {
                    return Err(Refusal::fault(text!(
                        "the acceptance check reads the cold of frame class ",
                        frame_class.repr(),
                        ", which is no boolean"
                    )));
                }
            }
        }
        _ => false,
    };
    refuse(
        matches!(held("cold"), Value::Bool(class_cold) if *class_cold == frame_cold),
        || {
            text!(
                "class ",
                name,
                " is cold exactly when its frame class is the volume-loss control"
            )
        },
    )?;
    let packages = at(&ctx.document, "packages", "the manifest")?;
    let packages = at(packages, "packages", "the manifest's packages")?;
    let package = held("package");
    let owned = *package == Value::Null || package_owned(packages, package, name)?;
    refuse(owned, || {
        text!(
            "class ",
            name,
            " names package ",
            repr(package),
            ", whose manifest class is not ",
            name
        )
    })?;
    let declared = || {
        text!(
            "class ",
            name,
            " cites or declares unrun each evidence kind of ",
            listed(EVIDENCE),
            ", never both"
        )
    };
    let (Value::Object(evidence), Value::Object(unrun)) = (held("evidence"), held("unrun")) else {
        return refused(declared);
    };
    refuse(declares_each_kind(evidence, unrun), declared)?;
    let mut rows = BTreeSet::new();
    for (kind, columns) in evidence.iter() {
        let message = || text!("class ", name, " ", kind, " columns");
        let Value::Object(columns) = columns else {
            return refused(message);
        };
        refuse(
            !columns.is_empty()
                && columns
                    .iter()
                    .all(|(column, _)| COLUMNS.iter().any(|&at| *column == at)),
            message,
        )?;
        for (column, cites) in columns.iter() {
            let cites = match cites {
                Value::Array(items) if mf::texts(cites) => items,
                _ => {
                    return refused(|| {
                        text!(
                            "class ",
                            name,
                            " ",
                            kind,
                            " ",
                            column,
                            " citations are no distinct non-empty list"
                        )
                    });
                }
            };
            for cite in cites {
                let (judge, item) = citation(name, c, kind, column, cite, record, ctx)?;
                if *kind == "hardware" && *column == "retention" && is(judge, "comparison") {
                    rows.insert(item);
                }
            }
        }
    }
    let required = required_rows(frame)?;
    refuse(rows.is_empty() || required.is_subset(&rows), || {
        let missing = required
            .difference(&rows)
            .map(|row| Value::String(row.clone()))
            .collect();
        text!(
            "class ",
            name,
            " cites hardware retention rows without ",
            repr(&Value::Array(missing)),
            ": retention accounts for damage and the recent unprotected suffix"
        )
    })
}

/// `package_owned` holds where the manifest package `package` names `name` as its class; a package
/// the manifest lacks names no class.
fn package_owned(packages: &Value, package: &Value, name: &Text) -> Result<bool, Refusal> {
    let packages = mapping(packages, "the manifest's packages")?;
    hashable(package, "a class's package")?;
    let entry = match package {
        Value::String(package) => packages.get_text(package),
        _ => None,
    };
    match entry {
        None => Ok(false),
        Some(Value::Object(entry)) => Ok(entry
            .get("class")
            .is_some_and(|at| matches!(at, Value::String(at) if at == name))),
        Some(_) => Err(Refusal::fault(Text::from(
            "the acceptance check reads the class of a manifest package that is no object",
        ))),
    }
}

/// `declares_each_kind` holds where `evidence` and `unrun` share no kind, together hold each kind
/// of [`EVIDENCE`] and nothing more, and each unrun reason is a text.
fn declares_each_kind(evidence: &Object, unrun: &Object) -> bool {
    evidence.len().checked_add(unrun.len()) == Some(EVIDENCE.len())
        && EVIDENCE
            .iter()
            .all(|&kind| evidence.get(kind).is_some() != unrun.get(kind).is_some())
        && unrun.iter().all(|(_, why)| mf::text(why))
}

/// `required_rows` returns the row `term/stratum` of each stratum of each retention term whose
/// evidence holds `hardware`. It reads `comparison.cells` before checking any term and looks up
/// strata only for matching terms.
fn required_rows(frame: &Value) -> Result<BTreeSet<Text>, Refusal> {
    let cells = at(
        at(frame, "comparison", "the frame")?,
        "cells",
        "the frame's comparison",
    )?;
    let mut required = BTreeSet::new();
    for term in TERMS {
        let entry = at(
            at(frame, "fields", "the frame")?,
            term,
            "the frame's fields",
        )?;
        let evidence = at(entry, "evidence", "a frame field")?;
        if search(&word("hardware"), evidence, "a frame field's evidence")? {
            let strata = mapping(cells, "the comparison's cells")?.get(term);
            let strata = match strata {
                Some(strata) => members(strata, "a row's strata")?,
                None => Cow::Owned(Vec::new()),
            };
            for stratum in strata.iter() {
                required.insert(text!(term, "/", str_of(stratum)));
            }
        }
    }
    Ok(required)
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
