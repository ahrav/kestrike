//! [`contradictions`] groups the reasons for each contradicted lift by gate; [`check_gates`] refuses
//! a malformed gate map or a contradicted lift; [`check`] runs every rule of the readiness record in
//! order to the first refusal and returns the check's report.
//!
//! A refusal is [`Refusal::refused`] with a sentence from [`need`] under the subject
//! `readiness record`. A read of a member from a value of another shape, or from a value that lacks
//! it, is [`Refusal::fault`].
//!
//! The three functions need every value they read to nest within [`crate::json::MAX_DEPTH`]
//! levels, the JSON reader's limit: writing a value into a reason and copying a value recurse once
//! per level of its nesting.

use std::collections::BTreeSet;

use super::{
    Committed, END, GATE_KEYS, GATES, HARDWARE, KEYS, KINDS, OWNER_INPUTS, PARENT_KEYS, PINS,
    PLAN_KEYS, PLATFORM, STANDING, STANDING_PINS, SUBJECT, check_alarms, check_classes, check_fis,
    check_gameday_catalog, check_gamedays, check_items, check_launch, check_pins, check_runbooks,
    filled, monitors, need,
};
use crate::hit_gate::{self, Refusal};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{self, COLUMNS, Sources};
use crate::python;
use crate::text::{Text, text};

const STORE: &str = "store";

fn fault(sentence: Text) -> Refusal {
    Refusal::fault(sentence)
}

/// `member` returns the object member named `key`. It returns a fault for an object without `key`
/// and for a value of any other type.
fn member<'v>(value: &'v Value, key: &str, what: &str) -> Result<&'v Value, Refusal> {
    match value {
        Value::Object(object) => object
            .get(key)
            .ok_or_else(|| fault(text!(what, " holds no member ", key))),
        other => Err(fault(text!(
            what,
            " is of type ",
            python::type_name(other),
            ", which holds no member ",
            key
        ))),
    }
}

/// `subscript` returns an object's member under a text `key`, or an array's member at an integer
/// or boolean `key`, where a negative index counts from the end. Every other pair, and a member that
/// is absent, is a fault.
fn subscript<'v>(value: &'v Value, key: &Value, what: &str) -> Result<&'v Value, Refusal> {
    let found = match (value, key) {
        (Value::Object(object), Value::String(name)) => object.get_text(name),
        (Value::Array(items), Value::Integer(at)) => index(items, at),
        (Value::Array(items), Value::Bool(at)) => items.get(usize::from(*at)),
        _ => None,
    };
    found.ok_or_else(|| {
        let shown = match key {
            Value::Array(_) | Value::Object(_) => text!("of type ", python::type_name(key)),
            _ => Text::from(python::repr(key)),
        };
        fault(text!(
            what,
            " of type ",
            python::type_name(value),
            " holds no member ",
            shown
        ))
    })
}

fn index<'v>(items: &'v [Value], at: &Integer) -> Option<&'v Value> {
    let at: i128 = at.to_string().parse().ok()?;
    let length = i128::try_from(items.len()).ok()?;
    let at = if at < 0 { at + length } else { at };
    items.get(usize::try_from(at).ok()?)
}

/// `holds` checks whether `needle` matches a text key of an object `container`, a member of an array
/// by [`python::same`], or a run of code points of a text. A number, a boolean or null yields
/// `Ok(false)` when `container` is an object. An array or an object tested against an object, a
/// value other than a text tested against a text, and a container of any other type are faults.
fn holds(container: &Value, needle: &Value, what: &str) -> Result<bool, Refusal> {
    match (container, needle) {
        (Value::Object(object), Value::String(key)) => Ok(object.get_text(key).is_some()),
        (Value::Object(_), Value::Array(_) | Value::Object(_)) => Err(fault(text!(
            "a member of type ",
            python::type_name(needle),
            " is tested as a key of ",
            what
        ))),
        (Value::Object(_), _) => Ok(false),
        (Value::Array(items), _) => Ok(items.iter().any(|item| python::same(item, needle))),
        (Value::String(text), Value::String(run)) => Ok(text.contains(run)),
        _ => Err(fault(text!(
            what,
            " of type ",
            python::type_name(container),
            " is tested for a member of type ",
            python::type_name(needle)
        ))),
    }
}

fn add(found: &mut Object, name: &str, why: Text) -> Result<(), Refusal> {
    extend(found, &Text::from(name), [Value::String(why)])
}

/// `extend` appends `whys` to the array under `name`, and inserts an array of `whys` at the end of
/// `found` where `name` is absent. A value under `name` that is no array is a fault.
fn extend(
    found: &mut Object,
    name: &Text,
    whys: impl IntoIterator<Item = Value>,
) -> Result<(), Refusal> {
    if let Some(key) = name.to_str() {
        return match found.get_mut(key) {
            Some(Value::Array(reasons)) => {
                reasons.extend(whys);
                Ok(())
            }
            Some(other) => Err(unextended(name, other)),
            None => {
                found.insert(name.clone(), Value::Array(whys.into_iter().collect()));
                Ok(())
            }
        };
    }
    match found.get_text(name) {
        Some(Value::Array(reasons)) => {
            let mut reasons = reasons.clone();
            reasons.extend(whys);
            found.insert(name.clone(), Value::Array(reasons));
        }
        Some(other) => return Err(unextended(name, other)),
        None => found.insert(name.clone(), Value::Array(whys.into_iter().collect())),
    }
    Ok(())
}

fn unextended(name: &Text, value: &Value) -> Refusal {
    fault(text!(
        "the reasons of gate ",
        name,
        " are of type ",
        python::type_name(value),
        ", which takes no further reason"
    ))
}

fn file<'f>(
    files: &'f [(&'static str, Option<Vec<u8>>)],
    key: &str,
) -> Result<Option<&'f [u8]>, Refusal> {
    let mut held = files.iter().filter(|(name, _)| *name == key);
    match (held.next(), held.next()) {
        (Some((_, data)), None) => Ok(data.as_deref()),
        (None, _) => Err(fault(text!("the pinned files hold no member ", key))),
        (Some(_), Some(_)) => Err(fault(text!(
            "the pinned files hold the member ",
            key,
            " twice"
        ))),
    }
}

fn store_column() -> Result<&'static str, Refusal> {
    COLUMNS
        .iter()
        .find(|(column, _)| *column == STORE)
        .map(|(_, label)| *label)
        .ok_or_else(|| fault(text!("the frame's columns hold no ", STORE, " column")))
}

/// `contradictions` returns each gate with the reasons a lift of it contradicts, gathered in the
/// order listed here, with reasons grouped under each gate name: the cases of [`END`] that
/// `ctx.quint_blocked` holds, the store column among `ctx.acceptance_gates`, each item of
/// `ctx.hit_gate_open`, any acceptance gate open, `trace-replay` among the acceptance record's
/// `unrun`, an unqualified preservation, the supported `aarch64` platform rows and their profile,
/// each pair of `deferred`, the pinned files of the gates [`PINS`] opens, then the reasons `judged`
/// holds for each gate of [`OWNER_INPUTS`]. A gate whose reasons are false by [`python::truthy`] is
/// left out.
///
/// Under a null pin, if `judged` contains the gate, `contradictions` appends its entries as
/// [`python::iterated`] gives them: an object's keys or a text's code points. Under a pin that is not
/// null `judged` holds the gate with an array. Each gate of [`OWNER_INPUTS`] takes the value `judged`
/// holds for it.
///
/// `deferred` pairs a gate id with the reason its lift stays deferred, and a gate that two pairs name
/// takes both reasons in the pairs' order; a pair whose gate stands outside [`GATES`] stays in the
/// result, and [`check_gates`] faults on it. Every value `record`, `ctx` and `judged` hold nests
/// within [`crate::json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `contradictions` returns a fault when `judged` lacks a required gate, when its value under a null
/// pin is a number, a boolean or null, when its value under any other pin is no array, when
/// `ctx.context.files` holds the key of a null pin twice, and when a member of `ctx` or `record` the
/// steps read is of another type or absent.
pub fn contradictions(
    record: &Object,
    ctx: &Committed,
    judged: &Object,
    deferred: &[(&str, &str)],
) -> Result<Object, Refusal> {
    let mut found = Object::new();
    let (open_gates, document) = (&ctx.acceptance_gates, &ctx.document);
    let blocked_keys: Option<BTreeSet<&Text>> = match &ctx.quint_blocked {
        Value::Object(blocked) => Some(blocked.iter().map(|(key, _)| key).collect()),
        _ => None,
    };
    let mut on_end = 0_usize;
    for case in &ctx.end_cases {
        let blocked = match (&blocked_keys, case) {
            (Some(keys), Value::String(case)) => keys.contains(case),
            _ => holds(&ctx.quint_blocked, case, "the Quint manifest's blocked")?,
        };
        if blocked {
            on_end += 1;
        }
    }
    if on_end > 0 {
        add(
            &mut found,
            "end-contract",
            text!(
                on_end,
                " cases of obligation ",
                END,
                " stay blocked in verification/quint/expected.json"
            ),
        )?;
    }
    let store = Text::from(store_column()?);
    if open_gates.contains(&store) {
        add(
            &mut found,
            "store-qualification",
            text!("acceptance.py check lists the store gate ", store.repr()),
        )?;
    }
    let qualification = member(document, "qualification", "the hardware manifest")?;
    for item in &ctx.hit_gate_open {
        add(
            &mut found,
            "real-path",
            text!("the manifest's hit-gate qualification is open: ", item),
        )?;
    }
    if !open_gates.is_empty() {
        add(
            &mut found,
            "acceptance",
            text!(
                "acceptance.py check lists ",
                open_gates.len(),
                " open gates, so no receipt is accepted"
            ),
        )?;
    }
    let unrun = member(&ctx.context.acceptance, "unrun", "the acceptance record")?;
    let replay = Value::String(Text::from("trace-replay"));
    if holds(unrun, &replay, "the acceptance record's unrun")? {
        add(
            &mut found,
            "trace-replay",
            text!("the acceptance record lists trace-replay as an unrun domain"),
        )?;
    }
    preservation(&mut found, qualification)?;
    platform_rows(&mut found, document, qualification)?;
    for (name, why) in deferred {
        add(&mut found, name, Text::from(*why))?;
    }
    pinned_gates(&mut found, record, ctx, judged)?;
    for key in OWNER_INPUTS {
        let reasons = judged
            .get(key)
            .ok_or_else(|| fault(text!("the judged reasons hold no gate ", key)))?;
        found.insert(key, reasons.clone());
    }
    Ok(found
        .into_members()
        .filter(|(_, why)| python::truthy(why))
        .fold(Object::new(), |mut kept, (name, why)| {
            kept.insert(name, why);
            kept
        }))
}

/// `preservation` adds the reason of a preservation whose `qualified` is other than `true`.
fn preservation(found: &mut Object, qualification: &Value) -> Result<(), Refusal> {
    let preservation = member(
        qualification,
        "preservation",
        "the hardware manifest's qualification",
    )?;
    let what = "the preservation qualification";
    if !matches!(member(preservation, "qualified", what)?, Value::Bool(true)) {
        let obligation = member(preservation, "obligation", what)?;
        add(
            found,
            "suffix-damage",
            text!(
                "preservation ",
                python::str_of(obligation),
                " is unqualified"
            ),
        )?;
    }
    Ok(())
}

/// `platform_rows` adds the reasons of the `aarch64` platform rows whose names start with
/// [`PLATFORM`] and that read `supported: true`: with none, one under each gate of [`HARDWARE`];
/// otherwise, where the qualification's profile reads `runs` on none of those rows, one under
/// `real-path`.
fn platform_rows(
    found: &mut Object,
    document: &Value,
    qualification: &Value,
) -> Result<(), Refusal> {
    let platforms = match member(document, "platforms", "the hardware manifest")? {
        Value::Object(platforms) => platforms,
        other => return Err(itemless(text!("the hardware manifest's platforms"), other)),
    };
    let (prefix, machine) = (Text::from(PLATFORM), Value::String(Text::from("aarch64")));
    let mut rows = BTreeSet::new();
    for (name, row) in platforms.iter() {
        if !name.starts_with(&prefix) {
            continue;
        }
        let Value::Object(row) = row else {
            return Err(itemless(text!("platform row ", name), row));
        };
        if row
            .get("machine")
            .is_some_and(|value| python::equal(value, &machine))
            && matches!(row.get("supported"), Some(Value::Bool(true)))
        {
            rows.insert(name);
        }
    }
    if rows.is_empty() {
        for name in HARDWARE {
            add(
                found,
                name,
                text!(
                    "no ",
                    PLATFORM,
                    "* platform row of machine aarch64 reads supported: true"
                ),
            )?;
        }
        return Ok(());
    }
    let profiles = member(document, "profiles", "the hardware manifest")?;
    let profile = member(
        qualification,
        "profile",
        "the hardware manifest's qualification",
    )?;
    let chosen = subscript(profiles, profile, "the hardware manifest's profiles")?;
    let dispositions = match member(chosen, "platforms", "the qualification's profile")? {
        Value::Object(dispositions) => dispositions,
        other => {
            return Err(itemless(
                text!("the qualification's profile platforms"),
                other,
            ));
        }
    };
    let runs = Value::String(Text::from("runs"));
    if !dispositions
        .iter()
        .any(|(name, value)| rows.contains(name) && python::equal(value, &runs))
    {
        add(
            found,
            "real-path",
            text!(
                "profile ",
                python::str_of(profile),
                " reads runs on no supported ",
                PLATFORM,
                "* row"
            ),
        )?;
    }
    Ok(())
}

fn itemless(what: Text, value: &Value) -> Refusal {
    fault(text!(
        what,
        " of type ",
        python::type_name(value),
        " reads no member by name"
    ))
}

/// `pinned_gates` adds, for each entry of [`PINS`] that opens a gate, the reasons of its pin. A null
/// pin adds a null-pin reason, then any entries in `judged` for that gate; any other pin adds the
/// members of the gate's array in `judged`.
fn pinned_gates(
    found: &mut Object,
    record: &Object,
    ctx: &Committed,
    judged: &Object,
) -> Result<(), Refusal> {
    let pins = field(record, "pins")?;
    for &(key, path, opens) in &PINS {
        let Some(opens) = opens else {
            continue;
        };
        let unjudged = || fault(text!("the judged reasons hold no gate ", opens));
        if matches!(
            member(pins, key, "the readiness record's member pins")?,
            Value::Null
        ) {
            let exists = match file(&ctx.context.files, key)? {
                Some(_) => " although the file exists",
                None => "",
            };
            add(
                found,
                opens,
                text!(
                    "pin ",
                    key,
                    " is null, so the record pins no ",
                    path,
                    exists
                ),
            )?;
            if let Some(reasons) = judged.get(opens) {
                extend_members(found, &Text::from(opens), reasons)?;
            }
        } else {
            let reasons = judged.get(opens).ok_or_else(unjudged)?;
            let Value::Array(reasons) = reasons else {
                return Err(fault(text!(
                    "the reasons of gate ",
                    opens,
                    " are of type ",
                    python::type_name(reasons),
                    ", which joins no array"
                )));
            };
            extend(found, &Text::from(opens), reasons.iter().cloned())?;
        }
    }
    Ok(())
}

fn needed<T>(value: Option<T>, message: impl FnOnce() -> Text) -> Result<T, Refusal> {
    match value {
        Some(value) => Ok(value),
        None => Err(need(false, message, SUBJECT).expect_err("need refuses false")),
    }
}

fn keys_are(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len()
        && object
            .iter()
            .all(|(key, _)| keys.iter().any(|name| key.to_str() == Some(*name)))
}

fn listed(names: &[&str]) -> String {
    python::repr(&texts_of(names))
}

fn field<'r>(record: &'r Object, key: &str) -> Result<&'r Value, Refusal> {
    record
        .get(key)
        .ok_or_else(|| fault(text!("the readiness record holds no member ", key)))
}

fn object_of<'v>(value: &'v Value, keys: &[&str]) -> Option<&'v Object> {
    match value {
        Value::Object(object) if keys_are(object, keys) => Some(object),
        _ => None,
    }
}

fn lifted(gate: &Value) -> bool {
    matches!(gate, Value::Object(gate) if gate.get("lifted").is_some_and(python::truthy))
}

/// `extend_members` appends to the reasons under `name` the members [`python::iterated`] gives for
/// `whys`. When `whys` is a number, a boolean or null, `extend_members` returns a fault and leaves
/// `found` unchanged.
fn extend_members(found: &mut Object, name: &Text, whys: &Value) -> Result<(), Refusal> {
    let members = python::iterated(whys).ok_or_else(|| {
        fault(text!(
            "the reasons of gate ",
            name,
            " are of type ",
            python::type_name(whys),
            ", which gives no members"
        ))
    })?;
    extend(found, name, members.into_owned())
}

/// `reason_members` returns the members a join of `whys` reads: an array's members, an object's
/// keys or a text's code points. A number, a boolean, null, or a member that is no text is a fault.
fn reason_members<'w>(
    name: &Text,
    whys: &'w Value,
) -> Result<std::borrow::Cow<'w, [Value]>, Refusal> {
    let unjoined = |kind: &str| {
        fault(text!(
            "the reasons of gate ",
            name,
            " hold a value of type ",
            kind,
            ", which joins into no sentence"
        ))
    };
    let members = python::iterated(whys).ok_or_else(|| unjoined(python::type_name(whys)))?;
    match members.iter().find(|why| !matches!(why, Value::String(_))) {
        Some(other) => Err(unjoined(python::type_name(other))),
        None => Ok(members),
    }
}

/// `check_gates` requires `gates` to be an object whose keys match [`GATES`] in order. Each gate
/// must be an object with exactly the keys in [`GATE_KEYS`], [`filled`] values for `owner` and
/// `lifts_when`, and a boolean `lifted`. `check_gates` then takes each gate [`contradictions`] names,
/// in the order it gives them, and refuses the first that is lifted, with its reasons joined by `; `.
/// It returns the gates [`contradictions`] names with their reasons, in the order of [`GATES`].
///
/// `judged` and `deferred`, whose pairs hold a gate id and then a reason, pass to [`contradictions`]
/// unchanged, and every value `record`, `ctx` and `judged` hold nests within
/// [`crate::json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `check_gates` passes on the faults of [`contradictions`]. A record without `gates`, a named gate
/// outside the gate map, and a named gate whose reasons are a number, a boolean or null or hold a
/// member that is no text are faults; `check_gates` checks a named gate's reasons before its lift,
/// one gate at a time.
pub fn check_gates(
    record: &Object,
    ctx: &Committed,
    judged: &Object,
    deferred: &[(&str, &str)],
) -> Result<Object, Refusal> {
    let gates = match field(record, "gates")? {
        Value::Object(gates)
            if gates.len() == GATES.len()
                && gates
                    .iter()
                    .zip(GATES)
                    .all(|((name, _), gate)| name.to_str() == Some(gate)) =>
        {
            Some(gates)
        }
        _ => None,
    };
    let gates = needed(gates, || {
        text!("gates are not ", listed(&GATES), ", in order")
    })?;
    for (name, gate) in gates.iter() {
        need(
            object_of(gate, &GATE_KEYS).is_some_and(|gate| {
                gate.get("owner").is_some_and(filled)
                    && gate.get("lifts_when").is_some_and(filled)
                    && matches!(gate.get("lifted"), Some(Value::Bool(_)))
            }),
            || {
                text!(
                    "gate ",
                    name,
                    " is not ",
                    listed(&GATE_KEYS),
                    " with text owner and lifts_when and a boolean lifted"
                )
            },
            SUBJECT,
        )?;
    }
    let found = contradictions(record, ctx, judged, deferred)?;
    for (name, whys) in found.iter() {
        let gate = gates
            .get_text(name)
            .ok_or_else(|| fault(text!("the gate map holds no gate ", name)))?;
        let lifted = lifted(gate);
        let members = reason_members(name, whys)?;
        need(
            !lifted,
            || {
                let texts = members.iter().filter_map(|why| match why {
                    Value::String(why) => Some(why),
                    _ => None,
                });
                text!("gate ", name, " is lifted while ", Text::join("; ", texts))
            },
            SUBJECT,
        )?;
    }
    Ok(ordered(found))
}

fn ordered(mut found: Object) -> Object {
    let mut kept = Object::new();
    for gate in GATES {
        if let Some(why) = found.remove(gate) {
            kept.insert(gate, why);
        }
    }
    kept
}

fn texts(reasons: Vec<Text>) -> Value {
    Value::Array(reasons.into_iter().map(Value::String).collect())
}

fn texts_of(names: &[&str]) -> Value {
    Value::Array(
        names
            .iter()
            .map(|name| Value::String(Text::from(*name)))
            .collect(),
    )
}

/// `parented` requires `parent` to be an object with exactly the keys in [`PARENT_KEYS`] whose
/// `digest` and `specification` equal the acceptance record's parent's `digest` and `contract`, and
/// whose `plan` is an object of [`PLAN_KEYS`] naming `#255` at a body SHA-256.
fn parented(record: &Object, ctx: &Committed) -> Result<(), Refusal> {
    let parent = field(record, "parent")?;
    let pinned = member(&ctx.context.acceptance, "parent", "the acceptance record")?;
    let parent = needed(object_of(parent, &PARENT_KEYS), || {
        text!("parent keys are not ", listed(&PARENT_KEYS))
    })?;
    let what = "the acceptance record's parent";
    let same = python::equal(field(parent, "digest")?, member(pinned, "digest", what)?) && {
        let specification = field(parent, "specification")?;
        python::equal(specification, member(pinned, "contract", what)?)
    };
    need(
        same,
        || {
            text!(
                "parent specification is not #120 at the acceptance record's contract pin, or its ",
                "digest description differs"
            )
        },
        SUBJECT,
    )?;
    let plan = needed(object_of(field(parent, "plan")?, &PLAN_KEYS), || {
        text!("parent plan keys are not ", listed(&PLAN_KEYS))
    })?;
    need(
        python::equal(field(plan, "issue")?, &Value::String(Text::from("#255")))
            && measurement_frame::digest(field(plan, "body_sha256")?),
        || text!("parent plan is not #255 at a body SHA-256"),
        SUBJECT,
    )
}

/// `check` first compares `sources.root()` with `ctx.context.root` as given and returns a fault
/// naming both paths if they differ.
///
/// `check` runs the readiness record's rules in order to the first refusal: the record's keys, kind,
/// version and parent; [`check_pins`]; the kinds; [`check_alarms`], [`check_runbooks`] over
/// `sources`, [`check_fis`], [`check_gameday_catalog`] over the runbook ids and `owners`,
/// [`check_classes`], [`check_items`] and [`check_gamedays`] over the context whose `packages` the
/// catalog's check gave; then [`check_gates`] over the reasons of [`monitors`], the runbooks' check,
/// [`check_launch`], the items' check and the game-day check, appended under each gate in that
/// order. Each gate of [`STANDING`] that is not lifted and whose pin of [`STANDING_PINS`] is not
/// null takes its standing reason last.
///
/// The report holds `gates`, the ids of the gates not lifted in the record's order; `open`, the
/// reasons of each gate in the order of [`GATES`]; the members of the class check and of the items'
/// check; `gamedays`; `runbooks`, the runbooks' statuses; `alarm_cross_check`; and `verdict`,
/// `NOT READY`.
///
/// The caller builds `sources` and `ctx.context` over one absolute, resolved checkout path. Through
/// [`check_runbooks`], `sources` can start Git, Cargo, the lister and the Python command.
/// `deferred` pairs a gate id with the reason its lift stays deferred, a gate that two pairs name
/// taking both reasons, and `owners` pairs a package id with its owning judge's key, the first pair
/// for an id naming its judge; a caller usually passes [`super::DEFERRED`] and
/// [`super::GAMEDAY_JUDGES`]. Every value `record` and `ctx` hold nests within
/// [`crate::json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `check` propagates each check's refusals and faults. A missing `parent` in
/// `ctx.context.acceptance`, a missing `digest` in that parent, a missing `contract` when the
/// digests are equal, and an acceptance record or a parent that is no object are faults.
pub fn check(
    record: &Value,
    ctx: &Committed,
    sources: &mut Sources,
    deferred: &[(&str, &str)],
    owners: &[(&str, &str)],
) -> Result<Object, Refusal> {
    if sources.root() != ctx.context.root.as_path() {
        return Err(fault(text!(
            "the sources' root ",
            sources.root(),
            " is not the context's root ",
            ctx.context.root.as_path()
        )));
    }
    let record = needed(object_of(record, &KEYS), || {
        text!("keys are not ", listed(&KEYS))
    })?;
    need(
        python::equal(
            field(record, "record")?,
            &Value::String(Text::from("failover-readiness")),
        ) && hit_gate::integer(field(record, "version")?, Some(&Integer::from(1_u64)), None),
        || text!("record kind and version"),
        SUBJECT,
    )?;
    parented(record, ctx)?;
    check_pins(record, &ctx.context)?;
    need(
        python::equal(field(record, "kinds")?, &texts_of(&KINDS)),
        || text!("kinds are not ", listed(&KINDS)),
        SUBJECT,
    )?;
    let alarms = check_alarms(&ctx.context)?;
    let (statuses, cross_check, runbook_reasons) =
        check_runbooks(record, &ctx.context, alarms.as_ref(), sources)?;
    check_fis(&ctx.context)?;
    let ids = statuses.iter().map(|(id, _)| id.clone()).collect();
    let packages = check_gameday_catalog(&ctx.context, &ids, owners)?;
    let mut context = ctx.context.clone();
    context.packages = packages;
    let classes = check_classes(record, &context)?;
    let (items, item_reasons) = check_items(record, &context, &ids)?;
    let (gamedays, staged) = check_gamedays(record, &context)?;
    let mut judged = Object::new();
    judged.insert("monitors", texts(monitors(alarms.as_ref())?));
    let launch = check_launch(record)?;
    for reasons in [runbook_reasons, launch, item_reasons, staged] {
        for (name, whys) in reasons.into_members() {
            match whys {
                Value::Array(whys) => extend(&mut judged, &name, whys)?,
                other => extend_members(&mut judged, &name, &other)?,
            }
        }
    }
    let mut found = check_gates(record, ctx, &judged, deferred)?;
    let gates = field(record, "gates")?;
    let pins = field(record, "pins")?;
    for (name, reason) in STANDING {
        let key = STANDING_PINS
            .iter()
            .find(|(gate, _)| *gate == name)
            .map(|(_, key)| *key)
            .ok_or_else(|| fault(text!("the standing pins hold no gate ", name)))?;
        if !lifted(member(gates, name, "the gate map")?)
            && !matches!(
                member(pins, key, "the readiness record's member pins")?,
                Value::Null
            )
        {
            add(&mut found, name, Text::from(reason))?;
        }
    }
    let unlifted = match gates {
        Value::Object(gates) => gates
            .iter()
            .filter(|(_, gate)| !lifted(gate))
            .map(|(name, _)| Value::String(name.clone()))
            .collect(),
        other => {
            return Err(itemless(text!("the readiness record's gates"), other));
        }
    };
    let mut report = Object::new();
    report.insert("gates", Value::Array(unlifted));
    report.insert("open", Value::Object(ordered(found)));
    for (name, part) in classes.into_members().chain(items.into_members()) {
        report.insert(name, part);
    }
    report.insert("gamedays", Value::Object(gamedays));
    report.insert("runbooks", Value::Object(statuses));
    report.insert("alarm_cross_check", Value::String(cross_check));
    report.insert("verdict", Value::String(Text::from("NOT READY")));
    Ok(report)
}

#[cfg(test)]
#[path = "check_tests.rs"]
pub(crate) mod tests;
