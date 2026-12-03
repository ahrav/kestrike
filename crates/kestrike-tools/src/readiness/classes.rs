//! The rules that hold the readiness record's source table, its class rows with their citations, and
//! its map of failure classes to the acceptance record and the game-day packages a [`Context`] holds.
//! Each check reads decoded values alone and refuses at the first rule broken. [`check_classes`] reads,
//! in this order, the record's `sources`, `classes` and `unmapped`, the acceptance record's classes, the
//! source table's shape, each source, the reserved name `gameday`, the class table's shape, the names of
//! both tables, the sources named like the acceptance record, each class row, the sources no row cites,
//! the delegated rows, the reasons of `unmapped`, the failure-class map and, for its report, the
//! acceptance record's classes as an object, the class of each row delegated to that record and the
//! class's `unrun` kinds. It walks the source table and the class table in document order and lists the
//! `unrun` kinds in the order of the evidence kinds.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use super::{
    CLASS_KEYS, Cited, Context, DELEGATE, DELEGATED_FAILURE_CLASSES, FAILURE_CLASSES, GAMEDAY,
    GAMEDAYS, KINDS, MODE_KINDS, SUBJECT, filled, is_name, is_requirement, need,
};
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::measurement_frame::{EVIDENCE, texts};
use crate::python;
use crate::text::{Text, is_space, text};

fn fault(what: impl crate::text::Piece) -> Refusal {
    Refusal::fault(text!(what))
}

fn string(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn listed<T: crate::text::Piece>(items: impl IntoIterator<Item = T>) -> Text {
    python::str_of(&Value::Array(
        items
            .into_iter()
            .map(|item| Value::String(text!(item)))
            .collect(),
    ))
}

fn kinds() -> Text {
    listed(KINDS)
}

fn among(value: &Value, members: &[&str]) -> bool {
    matches!(value, Value::String(text) if members.iter().any(|member| *text == *member))
}

fn keys_within(object: &Object, members: &[&str]) -> bool {
    object
        .iter()
        .all(|(key, _)| members.iter().any(|member| *key == *member))
}

/// Whether the keys of `object` are exactly `members`, a list of distinct names.
fn keys_are(object: &Object, members: &[&str]) -> bool {
    object.len() == members.len() && keys_within(object, members)
}

fn white(text: &Text) -> bool {
    text.code_points().all(is_space)
}

/// Whether `container` holds `member` as Python's `in` reads it: a key of an object, a member of an
/// array by [`python::same`], or a run of code points of a text; a fault for any other value.
fn holds(container: &Value, member: &Text, what: impl FnOnce() -> Text) -> Result<bool, Refusal> {
    match container {
        Value::Object(object) => Ok(object.get_text(member).is_some()),
        Value::Array(items) if items.is_empty() => Ok(false),
        Value::Array(items) => {
            let needle = Value::String(member.clone());
            Ok(items.iter().any(|item| python::same(item, &needle)))
        }
        Value::String(text) => Ok(text.contains(member)),
        other => Err(fault(text!(
            what(),
            " is no object, array or text but ",
            python::type_name(other)
        ))),
    }
}

fn needed<T>(value: Option<T>, message: impl FnOnce() -> Text) -> Result<T, Refusal> {
    match value {
        Some(value) => Ok(value),
        None => Err(need(false, message, SUBJECT).expect_err("need refuses false")),
    }
}

/// The acceptance record's `classes`. Returns a fault when the record is no object or holds no
/// `classes`.
fn acceptance_classes(ctx: &Context) -> Result<&Value, Refusal> {
    let Value::Object(acceptance) = &ctx.acceptance else {
        return Err(fault(text!(
            "the acceptance record is no object but ",
            python::type_name(&ctx.acceptance)
        )));
    };
    acceptance
        .get("classes")
        .ok_or_else(|| fault("the acceptance record holds no classes"))
}

/// The names of the acceptance record's sources, and the ids it cites: each text among the members of
/// each source's `records`, an absent list read as empty, and each class's `package` that is a text.
/// Returns a fault when the record, its `sources`, a source, its `classes` or a class is no object,
/// when `sources`, `classes` or a class's `package` is absent, when `records` is a number, a boolean or
/// null, or when a member of `records` or a package is an array or an object.
pub fn acceptance_cited(acceptance: &Value) -> Result<Cited, Refusal> {
    let Value::Object(acceptance) = acceptance else {
        return Err(fault("the acceptance record is no object"));
    };
    let sources = match acceptance.get("sources") {
        Some(Value::Object(sources)) => sources,
        Some(_) => return Err(fault("the acceptance record's sources are no object")),
        None => return Err(fault("the acceptance record holds no sources")),
    };
    let mut ids = BTreeSet::new();
    let mut cited = |id: &Value, what: &dyn Fn() -> Text| match id {
        Value::String(id) => {
            ids.insert(id.clone());
            Ok(())
        }
        Value::Array(_) | Value::Object(_) => Err(fault(text!(
            what(),
            " is an array or an object, which names no receipt"
        ))),
        _ => Ok(()),
    };
    for (name, source) in sources.iter() {
        let Value::Object(source) = source else {
            return Err(fault(text!("acceptance source ", name, " is no object")));
        };
        let Some(records) = source.get("records") else {
            continue;
        };
        let members = python::iterated(records).ok_or_else(|| {
            fault(text!(
                "the records of acceptance source ",
                name,
                " have no members"
            ))
        })?;
        for member in members.iter() {
            cited(member, &|| text!("a record of acceptance source ", name))?;
        }
    }
    let classes = match acceptance.get("classes") {
        Some(Value::Object(classes)) => classes,
        Some(_) => return Err(fault("the acceptance record's classes are no object")),
        None => return Err(fault("the acceptance record holds no classes")),
    };
    for (name, class) in classes.iter() {
        let Value::Object(class) = class else {
            return Err(fault(text!("acceptance class ", name, " is no object")));
        };
        let package = class
            .get("package")
            .ok_or_else(|| fault(text!("acceptance class ", name, " holds no package")))?;
        cited(package, &|| text!("the package of acceptance class ", name))?;
    }
    Ok(Cited {
        sources: sources.iter().map(|(name, _)| name.clone()).collect(),
        ids,
    })
}

/// The evidence kind of game-day package `package`, as the context's `packages` gives it: none when
/// `packages` is none or holds no entry `package` or a null one; an entry that Python reads as false
/// (an empty object, array or text, a zero, false) as it stands; otherwise the kind [`MODE_KINDS`]
/// pairs with the entry's `mode`. Returns a fault for a truthy entry that is no object, a truthy object
/// without `mode`, or a `mode` that [`MODE_KINDS`] holds no pair for.
pub fn gameday_kind(package: &Text, ctx: &Context) -> Result<Option<Value>, Refusal> {
    let Some(entry) = ctx
        .packages
        .as_ref()
        .and_then(|packages| packages.get_text(package))
    else {
        return Ok(None);
    };
    let entry = match entry {
        Value::Null => return Ok(None),
        entry if !python::truthy(entry) => return Ok(Some(entry.clone())),
        Value::Object(entry) => entry,
        _ => return Err(fault(text!("game-day package ", package, " is no object"))),
    };
    let mode = entry
        .get("mode")
        .ok_or_else(|| fault(text!("game-day package ", package, " holds no mode")))?;
    MODE_KINDS
        .iter()
        .find(|(name, _)| among(mode, &[name]))
        .map(|(_, kind)| Some(string(kind)))
        .ok_or_else(|| match mode {
            Value::String(mode) => fault(text!(
                "game-day package ",
                package,
                " holds the mode ",
                mode.repr(),
                ", which no kind is paired with"
            )),
            other => fault(text!(
                "game-day package ",
                package,
                " holds a mode that is ",
                python::type_name(other),
                ", which no kind is paired with"
            )),
        })
}

/// The source of citation `cite` of class `name`: the text before its first `:`. Refuses, in this order,
/// a citation whose source or item (the text behind that `:`) is empty or white space alone, one that
/// holds white space, and one whose source the acceptance record names or whose item is an id the
/// acceptance record cites.
pub fn one_home(name: &Text, cite: &Text, ctx: &Context) -> Result<Text, Refusal> {
    let (source, item) = cite.partition(b':');
    need(
        !white(&source) && !white(&item),
        || {
            text!(
                "class ",
                name,
                " cites ",
                cite.repr(),
                ", which names no source and item"
            )
        },
        SUBJECT,
    )?;
    need(
        !cite.code_points().any(is_space),
        || {
            text!(
                "class ",
                name,
                " cites ",
                cite.repr(),
                ", which holds whitespace"
            )
        },
        SUBJECT,
    )?;
    let Cited { sources, ids } = &ctx.acceptance_cited;
    let named = sources.contains(&source);
    need(
        !named && !ids.contains(&item),
        || {
            text!(
                "class ",
                name,
                " cites ",
                cite,
                ", whose receipt has two homes: the acceptance record cites ",
                if named { &source } else { &item }
            )
        },
        SUBJECT,
    )?;
    Ok(source)
}

/// The `kind` of `source` in the record's source table; none when the table holds no such source or
/// the source's `kind` is absent or null. Returns a fault when the record holds no `sources`, or when
/// the table or the source is no object.
fn source_kind<'a>(record: &'a Object, source: &Text) -> Result<Option<&'a Value>, Refusal> {
    let sources = source_table(record)?;
    entry_kind(source, sources.get_text(source))
}

fn source_table(record: &Object) -> Result<&Object, Refusal> {
    match record.get("sources") {
        Some(Value::Object(sources)) => Ok(sources),
        Some(_) => Err(fault("the readiness record's sources are no object")),
        None => Err(fault("the readiness record holds no sources")),
    }
}

fn entry_kind<'a>(source: &Text, entry: Option<&'a Value>) -> Result<Option<&'a Value>, Refusal> {
    match entry {
        None => Ok(None),
        Some(Value::Object(entry)) => Ok(entry
            .get("kind")
            .filter(|kind| !matches!(kind, Value::Null))),
        Some(_) => Err(fault(text!("source ", source, " is no object"))),
    }
}

/// The source of citation `cite`, which class `name`, a row of its own, lists under `kind`. Refuses, in
/// this order, what [`one_home`] refuses, a citation of the acceptance record, an item that names a
/// game-day package under a source other than `gameday`, a package [`gameday_kind`] gives no kind
/// for, a source whose kind the record's source table lacks, and a kind other than `kind`. Returns a
/// fault where [`gameday_kind`] returns one for a `gameday` citation, or where a citation of another
/// source reaches the source lookup and finds a `record` without `sources`, a source table that is no
/// object or a cited source that is no object.
pub fn check_citation(
    name: &Text,
    kind: &Text,
    cite: &Text,
    record: &Object,
    ctx: &Context,
) -> Result<Text, Refusal> {
    citation(name, kind, cite, &|source| source_kind(record, source), ctx)
}

type KindOf<'a> = dyn Fn(&Text) -> Result<Option<&'a Value>, Refusal> + 'a;

fn citation<'a>(
    name: &Text,
    kind: &Text,
    cite: &Text,
    kind_of: &KindOf<'a>,
    ctx: &Context,
) -> Result<Text, Refusal> {
    let source = one_home(name, cite, ctx)?;
    let (_, item) = cite.partition(b':');
    need(
        source != DELEGATE,
        || {
            text!(
                "class ",
                name,
                " cites ",
                cite,
                ": only a row delegated to the acceptance record cites it"
            )
        },
        SUBJECT,
    )?;
    need(
        source == GAMEDAY
            || !GAMEDAYS
                .iter()
                .any(|id| item.as_bytes().eq_ignore_ascii_case(id.as_bytes())),
        || {
            text!(
                "class ",
                name,
                " cites ",
                cite,
                ": only ",
                GAMEDAY,
                ":<GD-n> cites a game-day package"
            )
        },
        SUBJECT,
    )?;
    let found = if source == GAMEDAY {
        Cow::Owned(needed(gameday_kind(&item, ctx)?, || {
            text!(
                "class ",
                name,
                " cites ",
                cite,
                ", which names no package of the game-day catalog"
            )
        })?)
    } else {
        Cow::Borrowed(needed(kind_of(&source)?, || {
            text!(
                "class ",
                name,
                " cites ",
                cite,
                ", whose source ",
                &source,
                " is not in the source table"
            )
        })?)
    };
    need(
        python::equal(&found, &Value::String(kind.clone())),
        || {
            text!(
                "class ",
                name,
                " cites ",
                python::str_of(&found),
                " source ",
                &source,
                " under ",
                kind,
                ": a kind cell credits only its own evidence kind"
            )
        },
        SUBJECT,
    )?;
    Ok(source)
}

fn member<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("a checked row holds {key}"))
}

fn excluded_kind(exclusion: &Value) -> bool {
    matches!(exclusion, Value::Object(exclusion)
        if keys_are(exclusion, &["owner", "reason"])
            && filled(member(exclusion, "reason"))
            && filled(member(exclusion, "owner")))
}

/// With a non-null `delegated`, each citation other than `acceptance:<name>` passes [`one_home`], and
/// the result is empty. With `delegated` set to `acceptance`, the acceptance record's classes hold
/// `name`, [`DELEGATED_FAILURE_CLASSES`] pairs `name` with `failure_class`, and `evidence`
/// is `acceptance:<name>` alone under each kind of [`EVIDENCE`]. With any other delegate, `evidence` is
/// empty and `excluded` holds every kind. With a null `delegated`, a row that names a failure class
/// leaves at least one kind outside `excluded`, and each citation passes [`check_citation`], in
/// document order.
///
/// A row delegated to `acceptance` returns a fault when the acceptance record is no object, holds no
/// `classes`, or holds a `classes` that is a number, a boolean or null, and, once those classes hold
/// `name`, when [`DELEGATED_FAILURE_CLASSES`] lacks `name`. A row with a null `delegated` returns each
/// fault [`check_citation`] returns.
pub fn check_class(
    name: &Text,
    class: &Value,
    record: &Object,
    ctx: &Context,
) -> Result<BTreeSet<Text>, Refusal> {
    let index = OnceCell::new();
    let kind_of = |source: &Text| {
        let index = index
            .get_or_init(|| {
                source_table(record)
                    .map(|sources| sources.iter().map(|(name, entry)| (name, entry)).collect())
            })
            .as_ref()
            .map_err(Refusal::clone)?;
        let index: &BTreeMap<&Text, &Value> = index;
        entry_kind(source, index.get(source).copied())
    };
    class_row(name, class, &kind_of, ctx)
}

fn class_row<'a>(
    name: &Text,
    class: &Value,
    kind_of: &KindOf<'a>,
    ctx: &Context,
) -> Result<BTreeSet<Text>, Refusal> {
    let row = needed(
        match class {
            Value::Object(row) if keys_are(row, &CLASS_KEYS) => Some(row),
            _ => None,
        },
        || text!("class ", name, " keys are not ", listed(CLASS_KEYS)),
    )?;
    need(
        filled(member(row, "meaning")),
        || text!("class ", name, " meaning is no text"),
        SUBJECT,
    )?;
    let fc = member(row, "failure_class");
    let requirement = member(row, "requirement");
    let delegated = member(row, "delegated");
    let named = among(fc, &FAILURE_CLASSES) && matches!(requirement, Value::Null);
    let evidenced = matches!(fc, Value::Null)
        && matches!(requirement, Value::String(requirement) if is_requirement(requirement));
    need(
        named || evidenced,
        || {
            text!(
                "class ",
                name,
                " holds neither a failure class FC1 to FC12 with a null requirement nor a null ",
                "failure class with a requirement R1 to R12 or #120 R1 to R12"
            )
        },
        SUBJECT,
    )?;
    need(
        matches!(delegated, Value::Null) || filled(delegated),
        || text!("class ", name, " delegate is neither null nor a text"),
        SUBJECT,
    )?;
    let evidence = needed(
        match member(row, "evidence") {
            Value::Object(evidence)
                if keys_within(evidence, &KINDS)
                    && evidence.iter().all(|(_, cites)| texts(cites)) =>
            {
                Some(evidence)
            }
            _ => None,
        },
        || {
            text!(
                "class ",
                name,
                " evidence is no distinct non-empty citation list per kind of ",
                kinds()
            )
        },
    )?;
    let excluded = needed(
        match member(row, "excluded") {
            Value::Object(excluded)
                if keys_within(excluded, &KINDS)
                    && excluded
                        .iter()
                        .all(|(_, exclusion)| excluded_kind(exclusion)) =>
            {
                Some(excluded)
            }
            _ => None,
        },
        || {
            text!(
                "class ",
                name,
                " exclusions are not a {reason, owner} of text per kind of ",
                kinds()
            )
        },
    )?;
    let both: BTreeSet<&Text> = evidence
        .iter()
        .map(|(kind, _)| kind)
        .filter(|kind| excluded.get_text(kind).is_some())
        .collect();
    need(
        both.is_empty(),
        || {
            text!(
                "class ",
                name,
                " both cites and excludes ",
                listed(both.iter().copied())
            )
        },
        SUBJECT,
    )?;
    need(
        evidence.get("staging").is_some() || excluded.get("staging").is_some(),
        || {
            text!(
                "class ",
                name,
                " has neither a staging citation nor a written staging exclusion"
            )
        },
        SUBJECT,
    )?;
    let cites = || {
        evidence.iter().flat_map(|(kind, cites)| {
            let Value::Array(cites) = cites else {
                panic!("a checked citation list is an array, not {cites:?}");
            };
            cites.iter().map(move |cite| match cite {
                Value::String(cite) => (kind, cite),
                other => panic!("a checked citation is a text, not {other:?}"),
            })
        })
    };
    let own = text!(DELEGATE, ":", name);
    if !matches!(delegated, Value::Null) {
        for (_, cite) in cites().filter(|(_, cite)| **cite != own) {
            one_home(name, cite, ctx)?;
        }
    }
    if among(delegated, &[DELEGATE]) {
        need(
            holds(acceptance_classes(ctx)?, name, || {
                text!("the acceptance record's classes")
            })?,
            || {
                text!(
                    "class ",
                    name,
                    " is delegated to the acceptance record, which holds no such class"
                )
            },
            SUBJECT,
        )?;
        let (_, bound) = DELEGATED_FAILURE_CLASSES
            .iter()
            .find(|(class, _)| *name == *class)
            .ok_or_else(|| {
                fault(text!(
                    "class ",
                    name,
                    " is delegated to the acceptance record and is bound to no failure class"
                ))
            })?;
        need(
            python::equal(fc, &string(bound)),
            || {
                text!(
                    "class ",
                    name,
                    " is delegated to the acceptance record, whose ",
                    name,
                    " class evidences ",
                    *bound,
                    ", and names ",
                    python::str_of(fc)
                )
            },
            SUBJECT,
        )?;
        let mut only = Object::new();
        for kind in EVIDENCE {
            only.insert(kind, Value::Array(vec![Value::String(own.clone())]));
        }
        need(
            python::equal(member(row, "evidence"), &Value::Object(only)),
            || {
                text!(
                    "class ",
                    name,
                    " is delegated to the acceptance record and cites anything but ",
                    &own,
                    " under each of ",
                    listed(EVIDENCE)
                )
            },
            SUBJECT,
        )?;
        return Ok(BTreeSet::new());
    }
    if !matches!(delegated, Value::Null) {
        need(
            evidence.is_empty() && keys_are(excluded, &KINDS),
            || {
                text!(
                    "class ",
                    name,
                    " is delegated to ",
                    python::str_of(delegated),
                    " and cites evidence or leaves a kind unexcluded"
                )
            },
            SUBJECT,
        )?;
        return Ok(BTreeSet::new());
    }
    need(
        matches!(fc, Value::Null) || !keys_are(excluded, &KINDS),
        || {
            text!(
                "class ",
                name,
                " names ",
                python::str_of(fc),
                " and excludes every kind, so no evidence of its own can stand behind it"
            )
        },
        SUBJECT,
    )?;
    cites()
        .map(|(kind, cite)| citation(name, kind, cite, kind_of, ctx))
        .collect()
}

/// The acceptance record's classes are the names [`DELEGATED_FAILURE_CLASSES`] binds; otherwise the
/// refusal names both lists. Each source of `sources` is an object of exactly the keys `kind`, `owner`
/// and `evidence`, its `kind` one of [`KINDS`] and the other two filled. The source table reserves
/// `gameday`, `acceptance` and every name in `ctx.acceptance_cited.sources`. The class table is
/// non-empty, every source and class name satisfies [`is_name`], and each row passes [`check_class`] in
/// document order. The class rows cite every source, and the rows delegated to the acceptance record
/// are exactly its classes. Each `unmapped` key is a failure class with a filled reason. Each failure
/// class has either a row that names it or an `unmapped` reason, exclusively. Returns a fault where the
/// record holds no `sources`, `classes` or `unmapped`, where the acceptance record is no object, holds
/// no `classes`, or holds a `classes` that is a number, a boolean or null or that holds a member other
/// than a text, or where [`check_class`] or the read of a delegated class's `unrun` kinds returns one.
pub fn check_classes(record: &Object, ctx: &Context) -> Result<Object, Refusal> {
    let part = |key: &str| {
        record
            .get(key)
            .ok_or_else(|| fault(text!("the readiness record holds no ", key)))
    };
    let (sources, classes, unmapped) = (part("sources")?, part("classes")?, part("unmapped")?);
    let container = acceptance_classes(ctx)?;
    let members = python::iterated(container).ok_or_else(|| {
        fault(text!(
            "the acceptance record's classes are ",
            python::type_name(container),
            ", which has no members"
        ))
    })?;
    let bound: BTreeSet<Text> = DELEGATED_FAILURE_CLASSES
        .iter()
        .map(|(name, _)| Text::from(*name))
        .collect();
    let mut held = Vec::new();
    for member in members.iter() {
        let Value::String(name) = member else {
            return Err(fault(
                "a member of the acceptance record's classes is no text, so no sorted list names it",
            ));
        };
        held.push(name);
    }
    held.sort();
    if !(held.iter().all(|name| bound.contains(*name))
        && bound.iter().all(|name| held.contains(&name)))
    {
        return Err(Refusal::refused(text!(
            "readiness.py binds failure classes to the acceptance classes ",
            listed(&bound),
            ", and the acceptance record holds ",
            listed(held.iter().copied())
        )));
    }
    let reserved_names = &ctx.acceptance_cited.sources;
    let sources = needed(
        match sources {
            Value::Object(sources) => Some(sources),
            _ => None,
        },
        || text!("sources is no map of sources"),
    )?;
    for (name, source) in sources.iter() {
        let formed = matches!(source, Value::Object(source)
            if keys_are(source, &["evidence", "kind", "owner"])
                && among(member(source, "kind"), &KINDS)
                && filled(member(source, "owner"))
                && filled(member(source, "evidence")));
        need(
            formed,
            || {
                text!(
                    "source ",
                    name,
                    " is not {kind, owner, evidence} with a kind of ",
                    kinds(),
                    " and text owner and evidence"
                )
            },
            SUBJECT,
        )?;
    }
    need(
        sources.get(GAMEDAY).is_none(),
        || text!("source ", GAMEDAY, " names the game-day catalog"),
        SUBJECT,
    )?;
    let classes = needed(
        match classes {
            Value::Object(rows) if !rows.is_empty() => Some(rows),
            _ => None,
        },
        || text!("classes is no non-empty map of class rows"),
    )?;
    let mut misnamed: Vec<&Text> = sources
        .iter()
        .chain(classes.iter())
        .map(|(name, _)| name)
        .filter(|name| !is_name(name))
        .collect();
    misnamed.sort();
    need(
        misnamed.is_empty(),
        || {
            text!(
                "names ",
                listed(misnamed.iter().copied()),
                " are not lowercase words joined by hyphens"
            )
        },
        SUBJECT,
    )?;
    let reserved: BTreeSet<&Text> = sources
        .iter()
        .map(|(name, _)| name)
        .filter(|name| reserved_names.contains(*name) || **name == DELEGATE)
        .collect();
    need(
        reserved.is_empty(),
        || {
            text!(
                "sources ",
                listed(reserved.iter().copied()),
                " are named like the acceptance record or one of its sources"
            )
        },
        SUBJECT,
    )?;
    let kinds_by_source: BTreeMap<&Text, &Value> = sources
        .iter()
        .map(|(name, source)| match source {
            Value::Object(source) => (name, member(source, "kind")),
            other => panic!("a checked source is an object, not {other:?}"),
        })
        .collect();
    let kind_of = |source: &Text| Ok(kinds_by_source.get(source).copied());
    let mut cited = BTreeSet::new();
    for (name, class) in classes.iter() {
        cited.extend(class_row(name, class, &kind_of, ctx)?);
    }
    let uncited: BTreeSet<&Text> = kinds_by_source
        .keys()
        .copied()
        .filter(|name| !cited.contains(*name))
        .collect();
    need(
        uncited.is_empty(),
        || {
            text!(
                "sources ",
                listed(uncited.iter().copied()),
                " are cited by no class"
            )
        },
        SUBJECT,
    )?;
    let rows: Vec<(&Text, &Object)> = classes
        .iter()
        .map(|(name, row)| match row {
            Value::Object(row) => (name, row),
            other => panic!("a checked class row is an object, not {other:?}"),
        })
        .collect();
    let delegated_rows: BTreeSet<&Text> = rows
        .iter()
        .filter(|(_, row)| among(member(row, "delegated"), &[DELEGATE]))
        .map(|(name, _)| *name)
        .collect();
    need(
        delegated_rows.into_iter().eq(bound.iter()),
        || {
            text!(
                "the rows delegated to the acceptance record are not its classes ",
                listed(held.iter().copied())
            )
        },
        SUBJECT,
    )?;
    let unmapped = needed(
        match unmapped {
            Value::Object(reasons)
                if keys_within(reasons, &FAILURE_CLASSES)
                    && reasons.iter().all(|(_, reason)| filled(reason)) =>
            {
                Some(reasons)
            }
            _ => None,
        },
        || text!("unmapped is no reason per failure class"),
    )?;
    let rows_by_fc: Vec<(&str, Vec<&(&Text, &Object)>)> = FAILURE_CLASSES
        .iter()
        .map(|fc| {
            let named = rows
                .iter()
                .filter(|(_, row)| among(member(row, "failure_class"), &[fc]))
                .collect();
            (*fc, named)
        })
        .collect();
    let missing: Vec<Text> = rows_by_fc
        .iter()
        .filter(|(fc, named)| named.is_empty() && unmapped.get(fc).is_none())
        .map(|(fc, _)| Text::from(*fc))
        .collect();
    need(
        missing.is_empty(),
        || {
            text!(
                "failure classes ",
                listed(&missing),
                " are named by no class row and explained by no unmapped entry"
            )
        },
        SUBJECT,
    )?;
    let twice: Vec<&Text> = unmapped
        .iter()
        .map(|(fc, _)| fc)
        .filter(|fc| {
            rows_by_fc
                .iter()
                .any(|(class, named)| **fc == *class && !named.is_empty())
        })
        .collect();
    need(
        twice.is_empty(),
        || {
            text!(
                "failure classes ",
                listed(twice.iter().copied()),
                " are named by a class row and listed unmapped"
            )
        },
        SUBJECT,
    )?;
    let unheld: Vec<Text> = rows_by_fc
        .iter()
        .filter(|(_, named)| {
            !named.is_empty()
                && named
                    .iter()
                    .all(|(_, row)| keys_are(object(row, "excluded"), &KINDS))
        })
        .map(|(fc, _)| Text::from(*fc))
        .collect();
    need(
        unheld.is_empty(),
        || {
            text!(
                "failure classes ",
                listed(&unheld),
                " are named only by rows that exclude every kind, so no row can hold their evidence"
            )
        },
        SUBJECT,
    )?;
    let mut failure_classes = Object::new();
    for (fc, named) in &rows_by_fc {
        let names = named.iter().map(|(name, _)| Value::String((*name).clone()));
        failure_classes.insert(*fc, Value::Array(names.collect()));
    }
    let mut reported = Object::new();
    for (name, row) in &rows {
        reported.insert((*name).clone(), report_row(name, row, container)?);
    }
    let mut sections = Object::new();
    sections.insert("failure_classes", Value::Object(failure_classes));
    sections.insert("unmapped", Value::Object(unmapped.clone()));
    sections.insert("classes", Value::Object(reported));
    Ok(sections)
}

fn object<'a>(row: &'a Object, key: &str) -> &'a Object {
    match member(row, key) {
        Value::Object(object) => object,
        other => panic!("a checked {key} is an object, not {other:?}"),
    }
}

fn kinds_where(kinds: &[&str], test: impl Fn(&str) -> bool) -> Value {
    Value::Array(
        kinds
            .iter()
            .filter(|kind| test(kind))
            .map(|kind| string(kind))
            .collect(),
    )
}

fn report_row(name: &Text, row: &Object, classes: &Value) -> Result<Value, Refusal> {
    let (evidence, excluded) = (object(row, "evidence"), object(row, "excluded"));
    let mut reported = Object::new();
    for key in ["failure_class", "requirement", "delegated"] {
        reported.insert(key, member(row, key).clone());
    }
    let open = kinds_where(&KINDS, |kind| {
        evidence.get(kind).is_none() && excluded.get(kind).is_none()
    });
    reported.insert("open", open);
    reported.insert(
        "excluded",
        kinds_where(&KINDS, |kind| excluded.get(kind).is_some()),
    );
    if among(member(row, "delegated"), &[DELEGATE]) {
        let Value::Object(classes) = classes else {
            return Err(fault(text!(
                "the acceptance record's classes are no object but ",
                python::type_name(classes)
            )));
        };
        let class = match classes.get_text(name) {
            Some(Value::Object(class)) => class,
            _ => return Err(fault(text!("acceptance class ", name, " is no object"))),
        };
        let unrun = class
            .get("unrun")
            .ok_or_else(|| fault(text!("acceptance class ", name, " holds no unrun kinds")))?;
        let mut listed = Vec::new();
        for kind in EVIDENCE {
            let what = || text!("the unrun kinds of acceptance class ", name);
            if holds(unrun, &Text::from(kind), what)? {
                listed.push(string(kind));
            }
        }
        reported.insert("unrun", Value::Array(listed));
    }
    Ok(Value::Object(reported))
}

#[cfg(test)]
#[path = "classes_tests.rs"]
mod tests;
