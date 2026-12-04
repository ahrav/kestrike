//! The check of the whole acceptance record against a [`Context`] its caller built. [`check`]
//! returns the refusal of the first rule the record or the context breaks; for a record that passes,
//! it returns the open gates and the unrun domains. A [`Kind::Fault`](crate::hit_gate::Kind::Fault)
//! stands where a read meets a member that is absent or of a kind the read cannot take, or where a
//! sort compares two members that do not order. The check reads decoded values alone.
//!
//! The check writes a reason that is an array or an object through [`str_of`], which recurses once
//! for each level of the value's nesting, so it needs each value it reads within
//! [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels, the JSON reader's limit.

use crate::hit_gate::{Refusal, integer};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{self as mf, RecordKind};
use crate::python::{equal, iterated, less, repr, same, str_of, truthy};
use crate::text::{Text, text};

use super::record::{at, hashable, is, keys_are, mapping, refuse, word};
use super::{COLUMNS, Context, ISSUES, STORE, TERMS, VERDICT, check_class, check_source, need};

/// The properties the record's columns together map, a set.
pub const PROPERTIES: [&str; 10] = [
    "#120 P1", "#120 P2", "#120 P3", "#120 P4", "#120 P5", "#120 P6", "#120 P7", "#120 P8",
    "#120 P9", "#120 P10",
];

/// The top-level keys of the acceptance record, a set.
pub const KEYS: [&str; 14] = [
    "record",
    "version",
    "parent",
    "records",
    "columns",
    "sources",
    "classes",
    "retention",
    "quantitative",
    "reopen",
    "excluded",
    "unrun",
    "assumptions",
    "properties",
];

/// Each class that has a frame class, with that frame class.
pub const FRAMES: [(&str, &str); 3] = [
    ("host-loss", "warm-takeover"),
    ("same-host-restart", "same-host-restart"),
    ("actual-volume-loss", "volume-loss-control"),
];

/// The retention exclusions, in the record's order.
pub const EXCLUSIONS: [&str; 4] = [
    "recorded eviction",
    "acknowledged invalidation",
    "expiry",
    "successful replacement",
];

/// The outcomes that never satisfy preservation, in the record's order.
pub const NEVER: [&str; 4] = [
    "safe miss",
    "generic Stale eviction",
    "cold host-loss outcome",
    "all entries evicted",
];

/// The keys of the reopen claim, a set.
pub const REOPEN: [&str; 5] = ["claim", "owner", "contract", "requires", "insufficient"];

/// The evidence that alone reopens nothing, in the record's order.
pub const INSUFFICIENT: [&str; 2] = ["TableId detection", "an arbitrary generation jump"];

/// The unrun domains every record keeps.
pub const UNRUN: [&str; 3] = ["power-loss", "provider-phenomena", "store-restore"];

/// The assumptions every record holds.
pub const ASSUMED: [&str; 6] = [
    "model",
    "simulation",
    "proxy",
    "hardware",
    "store",
    "sizing",
];

const DIGESTS: [&str; 3] = ["digest", "specification", "contract"];

type Reopened<'r> = (&'r Object, &'r Object, Vec<(Text, Text)>);

/// `required` returns the value `found` holds, and the refusal of `message` where it holds none.
fn required<T>(found: Option<T>, message: impl FnOnce() -> Text) -> Result<T, Refusal> {
    refuse(found.is_some(), message)?;
    found.ok_or_else(|| fault_saying(Text::from("reads a value that a passing rule holds")))
}

fn fault_saying(sentence: Text) -> Refusal {
    Refusal::fault(text!("the acceptance check ", sentence))
}

fn members_owned(value: &Value, what: &str) -> Result<Vec<Value>, Refusal> {
    iterated(value)
        .map(|items| items.into_owned())
        .ok_or_else(|| {
            fault_saying(text!(
                "iterates ",
                what,
                ", which is no text, array or object"
            ))
        })
}

/// `distinct` returns the first occurrence of each member of `items` in input order, equal by
/// [`same`], after [`hashable`] passes each.
fn distinct(items: &[Value], what: &str) -> Result<Vec<Value>, Refusal> {
    let mut held: Vec<Value> = Vec::new();
    for item in items {
        hashable(item, what)?;
        if !held.iter().any(|at| same(at, item)) {
            held.push(item.clone());
        }
    }
    Ok(held)
}

/// `sorted` orders `items` by [`less`], equal members in their input order, and faults where two
/// members it compares do not order.
fn sorted(mut items: Vec<Value>, what: &str) -> Result<Vec<Value>, Refusal> {
    for next in 1..items.len() {
        let mut at = next;
        while at > 0 {
            match less(&items[at], &items[at - 1]) {
                Some(true) => items.swap(at, at - 1),
                Some(false) => break,
                None => {
                    return Err(fault_saying(text!(
                        "sorts ",
                        what,
                        ", whose members do not order"
                    )));
                }
            }
            at -= 1;
        }
    }
    Ok(items)
}

/// `search_text` looks for the text `needle` among an object's keys, an array's text members and
/// a text's substrings, and faults on a `haystack` of another kind.
fn search_text(needle: &Text, haystack: &Value, what: &str) -> Result<bool, Refusal> {
    match haystack {
        Value::Object(object) => Ok(object.get_text(needle).is_some()),
        Value::Array(items) => Ok(items
            .iter()
            .any(|item| matches!(item, Value::String(text) if text == needle))),
        Value::String(text) => Ok(text.contains(needle)),
        _ => Err(fault_saying(text!(
            "searches ",
            what,
            ", which is no text, array or object"
        ))),
    }
}

fn words(words: &[&str]) -> Value {
    Value::Array(words.iter().map(|&at| word(at)).collect())
}

fn listed_names(names: &[&str]) -> String {
    repr(&words(names))
}

fn sorted_unique(names: &[&str]) -> String {
    let mut names = names.to_vec();
    names.sort_unstable();
    names.dedup();
    listed_names(&names)
}

/// `sorted_names` formats `names` as a list in code point order, keeping duplicates.
fn sorted_names(names: &[&str]) -> String {
    let mut names = names.to_vec();
    names.sort_unstable();
    listed_names(&names)
}

fn sorted_texts(mut names: Vec<Text>) -> String {
    names.sort_unstable();
    repr(&Value::Array(
        names.into_iter().map(Value::String).collect(),
    ))
}

fn object_of(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

/// `same_names` holds where `one` and `other` hold the same names, each counted once.
fn same_names(one: &[&str], other: &[&str]) -> bool {
    one.iter().all(|name| other.contains(name)) && other.iter().all(|name| one.contains(name))
}

/// `check` applies the record's rules in order and stops at the first that fails. It runs
/// [`check_source`] for each source in document order with one `owner`, then [`check_class`] for
/// each class, and propagates their errors unchanged. For a passing record, `check` returns its
/// gates and its unrun domains.
///
/// The caller passes a record and a context whose values each nest within
/// [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels: `check` writes and copies values by
/// recursion, once per level.
///
/// Of two entries of one column in `ctx.rows`, `check` reads the first. A refusal over
/// `ctx.classes` lists a name the slice repeats once; a refusal over `ctx.kinds` lists it as often
/// as the slice holds it.
///
/// # Errors
///
/// `check` returns [`Kind::Refused`](crate::hit_gate::Kind::Refused) for the first rule that fails
/// over the record and the context. The subject is `judge` where `ctx.kinds` or `ctx.classes`
/// differ as sets from the verdict names or the frame classes, the second member of each pair of
/// [`FRAMES`], respectively, or
/// `ctx.rows` reads a field outside [`TERMS`] that the frame's comparison cells lack, and
/// `owner report` where `ctx.open` lacks an item of the owners' legs, phases or recovery; the
/// refusals of [`check_source`] and [`check_class`] keep their own subjects.
/// [`Kind::Fault`](crate::hit_gate::Kind::Fault) stands where a rule reads a member of the record
/// or the context that is missing or has the wrong kind, or sorts two members that do not order.
pub fn check(record: &Value, ctx: &Context) -> Result<(Vec<Text>, Vec<Text>), Refusal> {
    let frame = ctx.records.get(RecordKind::Frame).document();
    let policy = ctx.records.get(RecordKind::Policy).document();
    let record = required(object_of(record).filter(|at| keys_are(at, &KEYS)), || {
        text!("keys are not ", sorted_names(&KEYS))
    })?;
    let held = |key: &str| record.get(key).unwrap_or(&Value::Null);
    let one = Integer::from(1_u64);
    refuse(
        is(held("record"), "acceptance") && integer(held("version"), Some(&one), None),
        || Text::from("record kind and version"),
    )?;
    let parent = held_parent(object_of(held("parent")), frame)?;
    pinned(parent)?;
    let mut pins = Object::new();
    for kind in RecordKind::ALL {
        pins.insert(kind.name(), mf::pin(&ctx.records, kind)?);
    }
    pins.insert("sizing", word(&ctx.sizing_sha256));
    refuse(equal(held("records"), &Value::Object(pins)), || {
        Text::from(
            "the record pins are not the committed frame, statistics, policy and sizing worksheet",
        )
    })?;
    let verdicts = VERDICT.map(|(_, verdict)| verdict);
    need(
        same_names(&verdicts, ctx.kinds),
        || {
            text!(
                "package verdicts ",
                sorted_names(ctx.kinds),
                " are not one per column"
            )
        },
        "judge",
    )?;
    let framed = FRAMES.map(|(_, frame_class)| frame_class);
    need(
        same_names(&framed, ctx.classes),
        || {
            text!(
                "FRAMES ",
                sorted_names(&framed),
                " are not the frame classes ",
                sorted_unique(ctx.classes)
            )
        },
        "judge",
    )?;
    refuse(object_of(held("columns")).is_some_and(mapped), || {
        text!(
            "columns are not ",
            listed_names(&COLUMNS),
            ", together mapped to #120 P1 to P10"
        )
    })?;
    let (sources, classes) = required(
        object_of(held("sources")).zip(object_of(held("classes")).filter(|at| !at.is_empty())),
        || Text::from("sources"),
    )?;
    let mut owner = Object::new();
    for (name, source) in sources.iter() {
        check_source(name, source, record, ctx, &mut owner)?;
    }
    for (name, class) in classes.iter() {
        check_class(name, class, record, ctx)?;
    }
    one_cold(classes)?;
    frames_held(classes)?;
    packages_covered(classes, ctx)?;
    obligations_apart(sources, classes)?;
    retained(held("retention"))?;
    covered(held("quantitative"), policy)?;
    let (reopen, requires, owned) = reopened(held("reopen"), sources, &owner)?;
    let cited = cited(sources, classes, &owner, &owned)?;
    quoted(sources, &cited)?;
    kept(held("excluded"), classes, ctx)?;
    held_domains(
        held("unrun"),
        held("assumptions"),
        held("properties"),
        frame,
    )?;
    listings(record, classes, reopen, requires, ctx)
}

fn keyed<'v>(object: &'v Object, key: &Text, what: &str) -> Result<&'v Value, Refusal> {
    object.get_text(key).ok_or_else(|| {
        fault_saying(text!(
            "reads member ",
            key.repr(),
            " of ",
            what,
            ", which holds no such member"
        ))
    })
}

/// `held_parent` returns `parent` where its three digests equal the frame's, and reads the frame's
/// parent only where `parent` is an object.
fn held_parent<'r>(parent: Option<&'r Object>, frame: &Value) -> Result<&'r Object, Refusal> {
    let message = || Text::from("parent digests are not the frame's");
    let Some(parent) = parent else {
        return required(None, message);
    };
    let mut digests = Vec::new();
    for key in DIGESTS {
        digests.push(at(
            at(frame, "parent", "the frame")?,
            key,
            "the frame's parent",
        )?);
    }
    let matched = DIGESTS
        .iter()
        .zip(digests)
        .all(|(&key, digest)| same(parent.get(key).unwrap_or(&Value::Null), digest));
    required(matched.then_some(parent), message)
}

fn pinned(parent: &Object) -> Result<(), Refusal> {
    let ticket = parent.get("ticket").and_then(object_of).filter(|ticket| {
        keys_are(ticket, &["issue", "body_sha256"])
            && ticket.get("issue").is_some_and(|issue| is(issue, "#142"))
            && ticket.get("body_sha256").is_some_and(mf::digest)
    });
    refuse(
        keys_are(parent, &["digest", "specification", "contract", "ticket"]) && ticket.is_some(),
        || Text::from("the ticket pin"),
    )
}

/// `mapped` holds where the keys of `columns` are [`COLUMNS`] in order, each entry holds a `maps`
/// list and a `meaning` text alone, and the lists together hold every one of [`PROPERTIES`].
fn mapped(columns: &Object) -> bool {
    let ordered = columns.len() == COLUMNS.len()
        && columns
            .iter()
            .zip(COLUMNS)
            .all(|((key, _), column)| *key == column);
    let maps: Option<Vec<&Value>> = columns
        .iter()
        .map(|(_, entry)| {
            object_of(entry)
                .filter(|entry| {
                    keys_are(entry, &["maps", "meaning"])
                        && entry.get("maps").is_some_and(mf::texts)
                        && entry.get("meaning").is_some_and(mf::text)
                })
                .and_then(|entry| entry.get("maps"))
        })
        .collect();
    let holds = |maps: &Value, property: &str| matches!(maps, Value::Array(items) if items.iter().any(|at| is(at, property)));
    ordered
        && maps.is_some_and(|maps| {
            PROPERTIES
                .iter()
                .all(|&property| maps.iter().any(|&at| holds(at, property)))
        })
}

fn one_cold(classes: &Object) -> Result<(), Refusal> {
    let mut colds = 0_usize;
    for (_, class) in classes.iter() {
        colds += usize::from(matches!(at(class, "cold", "a class")?, Value::Bool(true)));
    }
    refuse(colds == 1, || Text::from("one class is the cold control"))
}

fn frames_held(classes: &Object) -> Result<(), Refusal> {
    let mut framed = Object::new();
    for (name, class) in classes.iter() {
        let frame_class = at(class, "frame", "a class")?;
        if *frame_class != Value::Null {
            framed.insert(name.clone(), frame_class.clone());
        }
    }
    let mut frames = Object::new();
    for (name, frame_class) in FRAMES {
        frames.insert(name, word(frame_class));
    }
    let frames = Value::Object(frames);
    refuse(equal(&Value::Object(framed), &frames), || {
        text!(
            "the classes do not hold the frame classes ",
            repr(&frames),
            ", so one would read another's rows"
        )
    })
}

fn packages_covered(classes: &Object, ctx: &Context) -> Result<(), Refusal> {
    let mut named = Vec::new();
    for (_, class) in classes.iter() {
        named.push(at(class, "package", "a class")?);
    }
    let packages = at(&ctx.document, "packages", "the manifest")?;
    let packages = at(packages, "packages", "the manifest's packages")?;
    let packages = distinct(
        &members_owned(packages, "the manifest's packages")?,
        "a manifest package",
    )?;
    refuse(
        packages
            .iter()
            .all(|package| named.iter().any(|&at| same(at, package))),
        || Text::from("the classes do not cover every manifest package"),
    )
}

fn obligations_apart(sources: &Object, classes: &Object) -> Result<(), Refusal> {
    for (name, source) in sources.iter() {
        if !is(at(source, "judge", "a source")?, "obligation") {
            continue;
        }
        let mut credited_colds: Vec<&Value> = Vec::new();
        for class in members_owned(at(source, "classes", "a source")?, "a source's classes")? {
            let Value::String(class) = class else {
                return Err(fault_saying(Text::from(
                    "reads a source's class that is no text among the record's classes",
                )));
            };
            let cold = at(
                keyed(classes, &class, "the record's classes")?,
                "cold",
                "a class",
            )?;
            if !credited_colds.iter().any(|&at| same(at, cold)) {
                credited_colds.push(cold);
            }
        }
        refuse(credited_colds.len() == 1, || {
            text!(
                "source ",
                name,
                " credits the cold control beside a warm class"
            )
        })?;
    }
    Ok(())
}

fn retained(retention: &Value) -> Result<(), Refusal> {
    let shaped = object_of(retention).filter(|retention| {
        keys_are(retention, &["set", "terms", "exclusions", "never"])
            && retention.get("set").is_some_and(mf::text)
            && retention
                .get("terms")
                .is_some_and(|terms| equal(terms, &words(&TERMS)))
    });
    let retention = required(shaped, || Text::from("retention terms"))?;
    let member = |key: &str| retention.get(key).unwrap_or(&Value::Null);
    refuse(equal(member("exclusions"), &words(&EXCLUSIONS)), || {
        text!(
            "eligible exclusions are not R2's ",
            listed_names(&EXCLUSIONS)
        )
    })?;
    refuse(equal(member("never"), &words(&NEVER)), || {
        text!(
            "the outcomes that never satisfy preservation are not ",
            listed_names(&NEVER)
        )
    })
}

fn covered(quantitative: &Value, policy: &Value) -> Result<(), Refusal> {
    let lists = object_of(quantitative).filter(|lists| {
        keys_are(lists, &COLUMNS) && lists.iter().all(|(_, at)| matches!(at, Value::Array(_)))
    });
    let lists = required(lists, || {
        Text::from("the quantitative map is no member list per column")
    })?;
    let mut listed_members = Vec::new();
    for column in COLUMNS {
        if let Some(Value::Array(items)) = lists.get(column) {
            listed_members.extend(items.iter().cloned());
        }
    }
    let listed_members = sorted(listed_members, "the quantitative map's members")?;
    let family = members_owned(at(policy, "family", "the policy")?, "the policy's family")?;
    let family = sorted(family, "the policy's family")?;
    refuse(
        listed_members.len() == family.len()
            && listed_members
                .iter()
                .zip(&family)
                .all(|(one, other)| same(one, other)),
        || Text::from("the quantitative map does not cover the policy family once"),
    )
}

/// `reopened` returns the reopen claim, its requirements and the record ids they name in document
/// order, each with the store source that owns it.
fn reopened<'r>(
    reopen: &'r Value,
    sources: &Object,
    owner: &Object,
) -> Result<Reopened<'r>, Refusal> {
    let claim = object_of(reopen).filter(|reopen| {
        keys_are(reopen, &REOPEN)
            && ["claim", "contract"]
                .iter()
                .all(|&key| reopen.get(key).is_some_and(mf::text))
            && reopen.get("owner").is_some_and(|at| is(at, STORE))
            && reopen
                .get("insufficient")
                .is_some_and(|at| equal(at, &words(&INSUFFICIENT)))
    });
    let reopen = required(claim, || Text::from("reopen claim"))?;
    let requires = reopen
        .get("requires")
        .and_then(object_of)
        .filter(|requires| keys_are(requires, &["namespace", "coverage"]));
    let requires = required(requires, || {
        Text::from(
            "a store-restore reopen rests on namespace and complete coverage evidence: TableId \
             detection or a generation jump alone reopens nothing",
        )
    })?;
    let mut needed = Vec::new();
    for (_, ids) in requires.iter() {
        if truthy(ids) {
            needed.extend(members_owned(ids, "a reopen requirement")?);
        }
    }
    let owned_by = reopen.get("owner").unwrap_or(&Value::Null);
    let mut named = requires
        .iter()
        .all(|(_, ids)| *ids == Value::Null || mf::texts(ids));
    let mut owned = Vec::new();
    for id in &needed {
        if !named {
            break;
        }
        match store_owned(id, owner, sources, owned_by)? {
            Some(pair) => owned.push(pair),
            None => named = false,
        }
    }
    refuse(named, || {
        text!(
            "reopen requirements name records of a ",
            str_of(owned_by),
            " store source or null"
        )
    })?;
    Ok((reopen, requires, owned))
}

/// `store_owned` returns `id` with its owning source where that source is store evidence of
/// `owned_by`, and `None` for an id that is no text, has no owner or has another owner.
fn store_owned(
    id: &Value,
    owner: &Object,
    sources: &Object,
    owned_by: &Value,
) -> Result<Option<(Text, Text)>, Refusal> {
    let Value::String(id) = id else {
        return Ok(None);
    };
    let Some(Value::String(name)) = owner.get_text(id) else {
        return Ok(None);
    };
    let source = keyed(sources, name, "the record's sources")?;
    let stored = is(at(source, "kind", "a source")?, "store")
        && equal(at(source, "issue", "a source")?, owned_by);
    Ok(stored.then(|| (id.clone(), name.clone())))
}

fn cited(
    sources: &Object,
    classes: &Object,
    owner: &Object,
    owned: &[(Text, Text)],
) -> Result<Vec<Text>, Refusal> {
    let mut cites: Vec<(Text, Text)> = Vec::new();
    for (_, class) in classes.iter() {
        let evidence = mapping(at(class, "evidence", "a class")?, "a class's evidence")?;
        for (_, columns) in evidence.iter() {
            for (_, listed) in mapping(columns, "a class's columns")?.iter() {
                for cite in members_owned(listed, "a column's citations")? {
                    let Value::String(cite) = cite else {
                        return Err(fault_saying(Text::from(
                            "partitions a citation that is no text",
                        )));
                    };
                    cites.push(cite.partition(b':'));
                }
            }
        }
    }
    let mut cited: Vec<Text> = Vec::new();
    let mut names: Vec<&Text> = cites.iter().map(|(source, _)| source).collect();
    names.extend(owned.iter().map(|(_, name)| name));
    for name in names {
        if !cited.contains(name) {
            cited.push(name.clone());
        }
    }
    let uncited: Vec<Text> = sources
        .iter()
        .map(|(name, _)| name)
        .filter(|name| !cited.contains(name))
        .cloned()
        .collect();
    refuse(
        uncited.is_empty() && cited.iter().all(|name| sources.get_text(name).is_some()),
        || {
            text!(
                "sources ",
                sorted_texts(uncited),
                " are cited by no class or reopen requirement"
            )
        },
    )?;
    let unused: Vec<Text> = owner
        .iter()
        .map(|(id, _)| id)
        .filter(|&id| {
            !cites.iter().any(|(_, item)| item == id)
                && !owned.iter().any(|(owned_id, _)| owned_id == id)
        })
        .cloned()
        .collect();
    refuse(unused.is_empty(), || {
        text!(
            "records ",
            sorted_texts(unused),
            " are cited by no class or reopen requirement"
        )
    })?;
    Ok(cited)
}

fn quoted(sources: &Object, cited: &[Text]) -> Result<(), Refusal> {
    let mut quoted = Vec::new();
    for name in cited {
        let source = keyed(sources, name, "the record's sources")?;
        quoted.push((
            at(source, "issue", "a source")?,
            at(source, "kind", "a source")?,
        ));
    }
    let mut unquoted: Vec<(&str, &str)> = ISSUES
        .into_iter()
        .filter(|&(issue, kind)| {
            !quoted
                .iter()
                .any(|&(at_issue, at_kind)| is(at_issue, issue) && is(at_kind, kind))
        })
        .collect();
    unquoted.sort_unstable();
    refuse(unquoted.is_empty(), || {
        let pairs: Vec<String> = unquoted
            .iter()
            .map(|&(issue, kind)| {
                format!(
                    "({}, {})",
                    Text::from(issue).repr(),
                    Text::from(kind).repr()
                )
            })
            .collect();
        text!("sources quote no receipt of [", pairs.join(", "), "]")
    })
}

/// `kept` reads the manifest's exclusions before testing `excluded`. It maps each text key in the
/// exclusions to its value in `excluded`, defaulting to `null`.
fn kept(excluded: &Value, classes: &Object, ctx: &Context) -> Result<(), Refusal> {
    let manifest = at(&ctx.document, "packages", "the manifest")?;
    let manifest = at(manifest, "excluded", "the manifest's packages")?;
    let message = || {
        Text::from(
            "excluded classes keep every manifest exclusion and its owner and the staging owners, \
             apart from the classes",
        )
    };
    let excluded = object_of(excluded).filter(|excluded| {
        excluded.iter().all(|(_, why)| mf::text(why))
            && !excluded
                .iter()
                .any(|(name, _)| classes.get_text(name).is_some())
    });
    let Some(excluded) = excluded else {
        return refuse(false, message);
    };
    let mut built = Object::new();
    for key in members_owned(manifest, "the manifest's exclusions")? {
        hashable(&key, "a manifest exclusion")?;
        if let Value::String(key) = key {
            let owner = excluded.get_text(&key).cloned().unwrap_or(Value::Null);
            built.insert(key, owner);
        }
    }
    let kept = matches!(manifest, Value::Object(_)) && equal(&Value::Object(built), manifest);
    refuse(kept && excluded.get("staging").is_some(), message)
}

fn held_domains(
    unrun: &Value,
    assumptions: &Value,
    properties: &Value,
    frame: &Value,
) -> Result<(), Refusal> {
    let keeps = |value: &Value, names: &[&str]| {
        object_of(value).is_some_and(|object| {
            names.iter().all(|&name| object.get(name).is_some())
                && object.iter().all(|(_, why)| mf::text(why))
        })
    };
    refuse(keeps(unrun, &UNRUN), || {
        text!("unrun domains do not keep ", listed_names(&UNRUN))
    })?;
    refuse(keeps(assumptions, &ASSUMED), || {
        text!("assumptions are not one per ", listed_names(&ASSUMED))
    })?;
    let entry = at(frame, "properties", "the frame")?;
    let entry = at(entry, "P-N-341", "the frame's properties")?;
    refuse(
        object_of(properties).is_some_and(|properties| {
            properties.len() == 1
                && properties
                    .get("P-N-341")
                    .is_some_and(|held| same(held, entry))
        }),
        || Text::from("properties are not the frame's P-N-341"),
    )
}

fn blocking(entry: &Value, what: &str) -> Result<Option<Text>, Refusal> {
    if !search_text(&Text::from("blocked"), entry, what)? {
        return Ok(None);
    }
    Ok(Some(str_of(at(entry, "blocked", what)?)))
}

/// For a record that passed all earlier rules, `listings` returns its gates and its unrun domains.
/// The unrun package legs, the blocked phases and the blocked recovery belong to the unrun
/// domains, and the owner report refuses a context whose `open` lacks one of them.
fn listings(
    record: &Object,
    classes: &Object,
    reopen: &Object,
    requires: &Object,
    ctx: &Context,
) -> Result<(Vec<Text>, Vec<Text>), Refusal> {
    let frame = ctx.records.get(RecordKind::Frame).document();
    let packages = at(&ctx.document, "packages", "the manifest")?;
    let packages = at(packages, "packages", "the manifest's packages")?;
    let mut legs = Object::new();
    for (name, package) in mapping(packages, "the manifest's packages")?.iter() {
        let unrun = at(package, "unrun", "a manifest package")?;
        for (leg, why) in mapping(unrun, "a manifest package's unrun legs")?.iter() {
            legs.insert(text!("package ", name, " leg ", leg), why.clone());
        }
    }
    let mut gates = Vec::new();
    for (name, class) in classes.iter() {
        if *at(class, "frame", "a class")? == Value::Null {
            gates.push(text!(
                "class ",
                name,
                " has no frame stratum or policy budget row, so its quantitative members read \
                 unscored"
            ));
        }
    }
    let qualification = at(&ctx.document, "qualification", "the manifest")?;
    let phases = at(qualification, "phases", "the qualification")?;
    let mut blocked = Vec::new();
    for (phase, entry) in mapping(phases, "the qualification's phases")?.iter() {
        if let Some(why) = blocking(entry, "a phase")? {
            blocked.push((phase, why));
        }
    }
    let recovery = at(qualification, "recovery", "the qualification")?;
    let recovery = blocking(recovery, "the recovery")?;
    let mut listed: Vec<Text> = legs
        .iter()
        .map(|(leg, why)| text!(leg, " is unrun: ", str_of(why)))
        .collect();
    listed.extend(
        blocked
            .iter()
            .map(|(phase, why)| text!("phase ", phase, " is blocked: ", why)),
    );
    listed.extend(
        recovery
            .iter()
            .map(|why| text!("recovery is blocked: ", why)),
    );
    need(
        listed.iter().all(|item| ctx.open.contains(item)),
        || Text::from("the owners' open items no longer name each unrun leg, phase and recovery"),
        "owner report",
    )?;
    gates.extend(
        ctx.open
            .iter()
            .filter(|item| !listed.contains(item))
            .cloned(),
    );
    gates.extend(blocked_cases(&ctx.quint)?);
    let store = mf::COLUMNS
        .iter()
        .find(|&&(column, _)| column == "store")
        .map(|&(_, label)| Text::from(label))
        .ok_or_else(|| fault_saying(Text::from("reads the store label of a frame lacking one")))?;
    gates.push(store);
    let mut unrun = Vec::new();
    let domains = record.get("unrun").unwrap_or(&Value::Null);
    for (name, why) in mapping(domains, "the record's unrun domains")?.iter() {
        unrun.push(text!(name, ": ", str_of(why)));
    }
    for (name, class) in classes.iter() {
        for (kind, why) in mapping(at(class, "unrun", "a class")?, "a class's unrun kinds")?.iter()
        {
            unrun.push(text!("class ", name, " ", kind, ": ", str_of(why)));
        }
    }
    uncited(classes, &mut unrun)?;
    unrun.extend(legs.iter().map(|(leg, why)| text!(leg, ": ", str_of(why))));
    unrun.extend(
        blocked
            .iter()
            .map(|(phase, why)| text!("hit-gate phase ", phase, ": ", why)),
    );
    unrun.extend(
        recovery
            .iter()
            .map(|why| text!("recovery qualification: ", why)),
    );
    unread(frame, ctx, &mut unrun)?;
    let owned_by = str_of(reopen.get("owner").unwrap_or(&Value::Null));
    for (key, ids) in requires.iter() {
        if *ids == Value::Null {
            unrun.push(text!(
                "the reopen claim is closed: no ",
                key,
                " record of ",
                owned_by
            ));
        }
    }
    Ok((gates, unrun))
}

/// `blocked_cases` returns one line for each distinct reason of the Quint manifest's blocked cases,
/// in sorted order, with the count of cases whose reason equals it.
fn blocked_cases(quint: &Value) -> Result<Vec<Text>, Refusal> {
    let blocked = at(quint, "blocked", "the Quint manifest")?;
    let reasons: Vec<Value> = mapping(blocked, "the Quint manifest's blocked cases")?
        .iter()
        .map(|(_, reason)| reason.clone())
        .collect();
    let distinct = distinct(&reasons, "a blocked case's reason")?;
    let lines = sorted(distinct, "the blocked cases' reasons")?
        .iter()
        .map(|reason| {
            let count = reasons.iter().filter(|&at| equal(at, reason)).count();
            text!(count, " model cases are blocked on ", str_of(reason))
        })
        .collect();
    Ok(lines)
}

/// `uncited` adds a line for each column a class cites no evidence under, by class, kind and
/// [`COLUMNS`]; the cold class's retention adds none.
fn uncited(classes: &Object, unrun: &mut Vec<Text>) -> Result<(), Refusal> {
    for (name, class) in classes.iter() {
        let cold = truthy(at(class, "cold", "a class")?);
        let evidence = mapping(at(class, "evidence", "a class")?, "a class's evidence")?;
        for (kind, columns) in evidence.iter() {
            let columns = mapping(columns, "a class's columns")?;
            for column in COLUMNS {
                if columns.get(column).is_none() && !(cold && column == "retention") {
                    unrun.push(text!(
                        "class ",
                        name,
                        " cites no ",
                        kind,
                        " evidence under ",
                        column
                    ));
                }
            }
        }
    }
    Ok(())
}

/// `unread` refuses a context whose rows read a field outside [`TERMS`] that the frame's comparison
/// cells lack. It reports the names missing from the cells in field order, then stage order, a
/// shared name in field order alone, and then each cell that `ctx.rows` leaves unread. Of two
/// entries of one column, it reads the first.
fn unread(frame: &Value, ctx: &Context, unrun: &mut Vec<Text>) -> Result<(), Refusal> {
    let cells = at(
        at(frame, "comparison", "the frame")?,
        "cells",
        "the frame's comparison",
    )?;
    let mut read: Vec<&str> = Vec::new();
    let mut columns: Vec<&str> = Vec::new();
    for &(column, fields) in ctx.rows {
        if columns.contains(&column) {
            continue;
        }
        columns.push(column);
        for &field in fields {
            if !read.contains(&field) {
                read.push(field);
            }
        }
    }
    let rows = members_owned(cells, "the comparison's cells")?;
    let held = distinct(&rows, "a comparison row")?;
    let missing: Vec<Text> = read
        .iter()
        .filter(|&&field| !TERMS.contains(&field) && !held.iter().any(|row| is(row, field)))
        .map(|&field| Text::from(field))
        .collect();
    need(
        missing.is_empty(),
        || {
            text!(
                "ROWS reads ",
                sorted_texts(missing),
                ", which are no comparison rows"
            )
        },
        "judge",
    )?;
    let fields = mapping(at(frame, "fields", "the frame")?, "the frame's fields")?;
    let stages = mapping(at(frame, "stages", "the frame")?, "the frame's stages")?;
    let mut names: Vec<&Text> = fields.iter().map(|(name, _)| name).collect();
    for (name, _) in stages.iter() {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    for name in names {
        if !search_text(name, cells, "the comparison's cells")? {
            unrun.push(text!(
                name,
                " is no comparison row, so no hardware citation measures it"
            ));
        }
    }
    for row in &rows {
        if !read.iter().any(|&field| is(row, field)) {
            unrun.push(text!(
                "comparison row ",
                str_of(row),
                " is read under no column"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
