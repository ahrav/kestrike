//! This module checks the fault-injection profile maps, the game-day catalog's head, budgets and
//! packages, and each package against the readiness record's items and class rows. Each check returns
//! the refusal of the first rule broken, in the order the rules stand here.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    BUDGETS, Context, GAMEDAY, GAMEDAY_ACTIONS, GAMEDAY_BOUNDS, GAMEDAY_KEYS, GAMEDAY_MODES,
    GAMEDAY_PREREQUISITES, GAMEDAY_SAFETY, GAMEDAYS, HOST_GUARD, HOST_STOPS, MODE_KINDS,
    RESTORATIONS, RUNBOOK_INDEX, SUBJECT, TBD, filled, need,
};
use crate::gameday::{self, package_digest};
use crate::hit_gate::{self, Refusal};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::texts;
use crate::python;
use crate::text::{Text, text};
use crate::tools::gameday_judge;

/// Each package that an owning judge grades, with the receipt's key of that judge.
pub const GAMEDAY_JUDGES: [(&str, &str); 1] = [(gameday::PACKAGE, gameday_judge::NAME)];

const PIN: &str = "gamedays_sha256";

/// A package whose digest document nests deeper than this many levels is a fault of
/// [`check_gamedays`], where `depth` counts an object of two or more members one level below its
/// own.
const DIGEST_DEPTH: usize = 988;

const PROFILES_WHAT: &str = "fault-injection profiles";

const CATALOG_WHAT: &str = "game-day catalog";

/// `required!(condition, what; pieces)` calls [`need`] with a message that `text!` joins from
/// `pieces` once `condition` has failed.
macro_rules! required {
    ($condition:expr, $what:expr; $($piece:expr),+ $(,)?) => {
        need($condition, || text!($($piece),+), $what)
    };
}

/// Requires the manifest to be an object whose `profiles` is an object of objects and whose
/// `eligible_types` is an object, and refuses either violation under the subject
/// `fault-injection profiles`; returns the manifest.
pub fn check_fis(ctx: &Context) -> Result<&Value, Refusal> {
    required!(admitted(&ctx.fis), PROFILES_WHAT;
        "it holds no profiles map of objects and no eligible_types map")?;
    Ok(&ctx.fis)
}

fn admitted(fis: &Value) -> bool {
    let Value::Object(fis) = fis else {
        return false;
    };
    matches!(fis.get("profiles"), Some(Value::Object(profiles))
        if profiles.iter().all(|(_, row)| matches!(row, Value::Object(_))))
        && matches!(fis.get("eligible_types"), Some(Value::Object(_)))
}

/// Refuses a malformed game-day catalog under the subject `game-day catalog` and returns its entries by
/// id, or `None`, with no rule run, where the bytes of the catalog's pin are `None`. `runbooks` holds
/// the runbook index's ids.
///
/// The rules run in order over `ctx.gamedays`: the head, the budgets in the order of [`BUDGETS`], the
/// entries in the order of [`GAMEDAYS`], then each entry's own rules in list order. `ctx.files` holds
/// the catalog's pin once; a pin held twice or not at all is a fault. An entry reads the profile row
/// it names in `ctx.fis`, and a manifest that [`check_fis`] refuses is a fault at that read. `owners`
/// pairs each package id with its owning judge's key, as [`GAMEDAY_JUDGES`] does: the first pair
/// for an id names the judge its entry holds, an id with no pair holds a null judge, and the
/// refusal's sentence names `GAMEDAY_JUDGES` whatever table `owners` is.
pub fn check_gameday_catalog(
    ctx: &Context,
    runbooks: &BTreeSet<Text>,
    owners: &[(&str, &str)],
) -> Result<Option<Object>, Refusal> {
    let mut held = ctx.files.iter().filter(|(key, _)| *key == PIN);
    match (held.next(), held.next()) {
        (Some((_, None)), None) => return Ok(None),
        (Some(_), None) => {}
        (None, _) => return Err(fault(&format!("the pinned files hold no member {PIN}"))),
        _ => {
            return Err(fault(&format!(
                "the pinned files hold the member {PIN} twice"
            )));
        }
    }
    let Some(catalog) = head(ctx.gamedays.as_ref()) else {
        return Err(refusal(CATALOG_WHAT, || {
            Text::from("the head is not failover-gamedays {version, run_rule, budgets, entries}")
        }));
    };
    let Some(budgets) = budgets_of(member_of(catalog, "budgets")) else {
        return Err(refusal(CATALOG_WHAT, || {
            text!(
                "budgets are not ",
                budget_units(),
                " by id and unit, each {unit, meaning, value null or positive}"
            )
        }));
    };
    let Some(entries) = entries_of(member_of(catalog, "entries")) else {
        return Err(refusal(CATALOG_WHAT, || {
            text!(
                "entries are not ",
                listed(GAMEDAYS),
                " of ",
                listed(GAMEDAY_KEYS)
            )
        }));
    };
    let mut by_id = Object::new();
    for entry in entries {
        let id = python::str_of(member_of(entry, "id"));
        let profile = check_package(entry, budgets, &ctx.fis)?;
        check_steps(entry, &id, profile, Some((runbooks, owners)))?;
        by_id.insert(id, Value::Object(entry.clone()));
    }
    Ok(Some(by_id))
}

fn refusal(what: &str, message: impl FnOnce() -> Text) -> Refusal {
    match need(false, message, what) {
        Err(refusal) => refusal,
        Ok(()) => unreachable!("need refuses a false condition"),
    }
}

fn head(catalog: Option<&Value>) -> Option<&Object> {
    let Some(Value::Object(catalog)) = catalog else {
        return None;
    };
    let keys = ["budgets", "catalog", "entries", "run_rule", "version"];
    let held = keyed(catalog, &keys)
        && python::equal(member_of(catalog, "catalog"), &value("failover-gamedays"))
        && hit_gate::integer(
            member_of(catalog, "version"),
            Some(&Integer::from(1_u64)),
            None,
        )
        && filled(member_of(catalog, "run_rule"));
    held.then_some(catalog)
}

fn budgets_of(budgets: &Value) -> Option<&Object> {
    let Value::Object(budgets) = budgets else {
        return None;
    };
    let held = budgets.len() == BUDGETS.len()
        && (budgets.iter().zip(BUDGETS)).all(|((key, budget), (name, unit))| {
            let Value::Object(budget) = budget else {
                return false;
            };
            let amount = member_of(budget, "value");
            *key == name
                && keyed(budget, &["meaning", "unit", "value"])
                && python::equal(member_of(budget, "unit"), &value(unit))
                && filled(member_of(budget, "meaning"))
                && (matches!(amount, Value::Null) || hit_gate::positive(amount))
        });
    held.then_some(budgets)
}

fn entries_of(entries: &Value) -> Option<Vec<&Object>> {
    let Value::Array(entries) = entries else {
        return None;
    };
    let entries = (entries.iter())
        .map(|entry| match entry {
            Value::Object(entry) if keyed(entry, &GAMEDAY_KEYS) => Some(entry),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let held = entries.len() == GAMEDAYS.len()
        && (entries.iter().zip(GAMEDAYS))
            .all(|(entry, id)| python::equal(member_of(entry, "id"), &value(id)));
    held.then_some(entries)
}

/// `check_package` checks the first seven rules of one entry in order, through its injection, and
/// refuses the first failure under `game-day catalog`; it returns the injection's profile, which
/// [`check_steps`] reads for the nine rules behind them. `check_package` faults for an id outside
/// [`GAMEDAYS`] before the mode rule, for an entry without `class` at the class rule, and for a
/// manifest that [`check_fis`] refuses at the read of the profile row an entry names. Any other
/// absent member yields null and fails the rule that reads it.
///
/// [`check_gameday_catalog`] has held `entry` to the keys of [`GAMEDAY_KEYS`], its id to one of
/// [`GAMEDAYS`] and `budgets` to [`BUDGETS`], so only the manifest fault is possible.
/// [`check_gamedays`] has held `budgets` to an object, and [`check_shape`] has held the id of
/// `entry` to the key the package stands under; `check_package` receives the package's own keys
/// and id, so that call can return any of the three faults.
fn check_package<'a>(
    entry: &'a Object,
    budgets: &Object,
    fis: &Value,
) -> Result<&'a Value, Refusal> {
    let at = |key: &str| member_of(entry, key);
    let name = python::str_of(at("id"));
    let mode =
        fixed(&GAMEDAY_MODES, &name).ok_or_else(|| fault("an entry's id has no fixed mode"))?;
    required!(python::equal(at("mode"), &value(mode)), CATALOG_WHAT;
        name, " mode is not ", mode, ", the mode GAMEDAY_MODES fixes")?;
    let class = held(entry, "class", "a package")?;
    required!(matches!(class, Value::Null) || filled(class), CATALOG_WHAT;
        name, " class is neither null nor a text")?;
    let claimed = filled(at("claim")) && texts(at("not_claimed")) && all_filled(at("not_claimed"));
    required!(claimed, CATALOG_WHAT; name, " claim and not_claimed")?;
    required!(texts(at("items")) && all_filled(at("items")), CATALOG_WHAT;
        "package ", name, " grades no item")?;
    let clauses = clauses_of(at("hypothesis"), budgets);
    let covered = clauses.as_ref().is_some_and(|clauses| {
        let graded: BTreeSet<&Text> = (clauses.iter())
            .flat_map(|clause| strings(member_of(clause, "items")))
            .collect();
        graded == strings(at("items")).collect()
    });
    required!(covered, CATALOG_WHAT; name, " hypothesis is no clause list whose bounds are budget ",
        "ids or null and whose items cover the package's")?;
    let bound: BTreeSet<(Text, Text)> = (clauses.iter().flatten())
        .filter_map(|clause| match member_of(clause, "bound") {
            Value::String(bound) => Some((bound, member_of(clause, "items"))),
            _ => None,
        })
        .flat_map(|(bound, items)| strings(items).map(|item| (bound.clone(), item.clone())))
        .collect();
    let fixed_bounds: BTreeSet<(Text, Text)> = (fixed(&GAMEDAY_BOUNDS, &name).unwrap_or_default())
        .iter()
        .map(|&(bound, item)| (Text::from(bound), Text::from(item)))
        .collect();
    required!(bound == fixed_bounds, CATALOG_WHAT; name, " binds the budgets ", pairs(&bound),
        " to its items, not the bindings ", pairs(&fixed_bounds), " GAMEDAY_BOUNDS fixes")?;
    let injection = at("injection");
    let profile = match injection {
        Value::Object(injection) => member_of(injection, "profile"),
        _ => &Value::Null,
    };
    let row = match profile {
        Value::String(profile) => profile_row(fis, profile)?,
        _ => None,
    };
    let action = fixed(&GAMEDAY_ACTIONS, &name);
    let shaped = matches!(injection, Value::Object(injection)
        if keyed(injection, &["action", "profile"]) && filled(member_of(injection, "action")));
    let held = shaped
        && match action {
            None => matches!(profile, Value::Null),
            Some(action) => row.is_some_and(|row| eligible(row, action, fis)),
        };
    required!(held, CATALOG_WHAT; name, " injection is no action with ", match action {
        Some(action) => text!("a fault-injection profile of the action ", action,
            " GAMEDAY_ACTIONS fixes"),
        None => Text::from("a null profile, the one GAMEDAY_ACTIONS fixes"),
    })?;
    Ok(profile)
}

/// `profile_row` returns the row of `fis` named by `profile`, or `None` where the table lacks it. A
/// manifest that [`check_fis`] refuses is a fault here, where the catalog first reads it.
fn profile_row<'a>(fis: &'a Value, profile: &Text) -> Result<Option<&'a Value>, Refusal> {
    if !admitted(fis) {
        return Err(fault(
            "the fault-injection profiles are of a shape check_fis refuses",
        ));
    }
    let profiles = match fis {
        Value::Object(fis) => fis.get("profiles"),
        _ => None,
    };
    Ok(match profiles {
        Some(Value::Object(profiles)) => profiles.get_text(profile),
        _ => None,
    })
}

/// Whether `row`, of a manifest [`check_fis`] admits, names `action` and `eligible_types` holds that
/// action as a key.
fn eligible(row: &Value, action: &str, fis: &Value) -> bool {
    let named = matches!(row, Value::Object(row)
        if python::equal(member_of(row, "action"), &value(action)));
    named
        && matches!(fis, Value::Object(fis)
        if matches!(fis.get("eligible_types"), Some(Value::Object(types)) if types.get(action).is_some()))
}

type Index<'a> = (&'a BTreeSet<Text>, &'a [(&'a str, &'a str)]);

/// `check_steps` checks nine rules in order, from `oracle` through `judge`, and returns the first
/// refusal. With `index` of `None` it returns after the prerequisites rule, ahead of the two rules
/// that read the runbook ids and the owning judges.
fn check_steps(
    entry: &Object,
    name: &Text,
    profile: &Value,
    index: Option<Index>,
) -> Result<(), Refusal> {
    let at = |key: &str| member_of(entry, key);
    let reached = matches!(at("oracle"), Value::Object(oracle)
        if keyed(oracle, &["expected", "reach"]) && oracle.iter().all(|(_, part)| filled(part)));
    required!(reached, CATALOG_WHAT;
        name, " oracle names no reach of its intended fault and no expected outcome")?;
    required!(texts(at("guardrail")) && all_filled(at("guardrail")), CATALOG_WHAT;
        name, " names no abort guardrail")?;
    let stops = HOST_STOPS.iter().any(|stop| *name == *stop);
    let guards: BTreeSet<&Text> = strings(at("guardrail")).collect();
    let guarded = HOST_GUARD
        .iter()
        .all(|guard| guards.contains(&Text::from(*guard)));
    required!(!stops || guarded, CATALOG_WHAT; name, " stops or restarts hosts, a partition or an ",
        "AZ without the abort guardrails ", listed(HOST_GUARD))?;
    let restoration = at("restoration");
    let class = match restoration {
        Value::Object(restoration) => member_of(restoration, "class"),
        _ => &Value::Null,
    };
    let restored = matches!(restoration, Value::Object(restoration)
        if keyed(restoration, &["class", "steps"])
            && RESTORATIONS.iter().any(|kind| python::same(class, &value(kind)))
            && filled(member_of(restoration, "steps")));
    required!(restored, CATALOG_WHAT;
        name, " restoration is no class of ", listed(RESTORATIONS), " with its steps")?;
    let automatic = python::equal(class, &value("automatic"));
    required!(!stops || !automatic, CATALOG_WHAT; name, " stops or restarts hosts, which stay ",
        "down until an operator step, so its restoration is not automatic")?;
    let tabletop = python::equal(at("mode"), &value("tabletop"));
    required!(!tabletop || (matches!(profile, Value::Null) && automatic), CATALOG_WHAT;
        name, " is a tabletop, which injects no fault and changes no state")?;
    let count = fixed(&GAMEDAY_PREREQUISITES, name)
        .ok_or_else(|| fault("an entry's id has no fixed count of prerequisites"))?;
    let prerequisites = at("prerequisites");
    let counted = python::len(prerequisites).is_some_and(|length| length as u64 == count);
    required!(texts(prerequisites) && all_filled(prerequisites) && counted, CATALOG_WHAT;
        name, " prerequisites are not ", count.to_string(), " distinct texts")?;
    let Some((runbooks, owners)) = index else {
        return Ok(());
    };
    let listed_runbooks = at("runbooks");
    let indexed = all_filled(listed_runbooks)
        && strings(listed_runbooks).all(|runbook| runbooks.contains(runbook));
    required!(indexed, CATALOG_WHAT; name, " names a runbook the index lacks")?;
    let judge = fixed(owners, name).map_or(Value::Null, value);
    required!(python::equal(at("judge"), &judge), CATALOG_WHAT; name, " judge is not ",
        python::repr(&judge), ", the owning judge GAMEDAY_JUDGES fixes: a package names its owning ",
        "judge by the receipt's key, that of the judge `judge` reruns over its records, or null ",
        "when none does")
}

fn clauses_of<'a>(hypothesis: &'a Value, budgets: &Object) -> Option<Vec<&'a Object>> {
    let Value::Array(clauses) = hypothesis else {
        return None;
    };
    (clauses.iter())
        .map(|clause| match clause {
            Value::Object(clause) if clause_held(clause, budgets) => Some(clause),
            _ => None,
        })
        .collect()
}

fn clause_held(clause: &Object, budgets: &Object) -> bool {
    let bounded = match member_of(clause, "bound") {
        Value::Null => true,
        Value::String(bound) => budgets.get_text(bound).is_some(),
        _ => false,
    };
    keyed(clause, &["bound", "clause", "items"])
        && filled(member_of(clause, "clause"))
        && bounded
        && texts(member_of(clause, "items"))
}

fn member_of<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&Value::Null)
}

fn value(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn keyed(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
}

fn fixed<T: Copy>(table: &[(&str, T)], name: &Text) -> Option<T> {
    table
        .iter()
        .find(|(key, _)| *name == *key)
        .map(|&(_, fixed)| fixed)
}

fn strings(value: &Value) -> impl Iterator<Item = &Text> {
    let members: &[Value] = match value {
        Value::Array(members) => members,
        _ => &[],
    };
    members.iter().filter_map(|member| match member {
        Value::String(text) => Some(text),
        _ => None,
    })
}

fn all_filled(value: &Value) -> bool {
    matches!(value, Value::Array(members) if members.iter().all(filled))
}

fn listed<'a>(texts: impl IntoIterator<Item = &'a str>) -> String {
    python::repr(&Value::Array(texts.into_iter().map(value).collect()))
}

fn listed_texts<'a>(texts: impl IntoIterator<Item = &'a Text>) -> String {
    python::repr(&Value::Array(
        texts.into_iter().cloned().map(Value::String).collect(),
    ))
}

fn pairs(pairs: &BTreeSet<(Text, Text)>) -> String {
    let written: Vec<String> = (pairs.iter())
        .map(|(bound, item)| format!("({}, {})", bound.repr(), item.repr()))
        .collect();
    format!("[{}]", written.join(", "))
}

fn budget_units() -> String {
    let mut units = Object::new();
    for (name, unit) in BUDGETS {
        units.insert(name, value(unit));
    }
    python::repr(&Value::Object(units))
}

/// `check_gamedays` checks the packages of `ctx.packages` in order and refuses the first broken rule
/// under the subject `readiness record`. A package's items match the items that cite it, its class is
/// one of their classes, it grades every class row that cites it, and each class row it grades cites it
/// under the package's kind. A bounded clause grades no floor item, the safety floor items match
/// [`GAMEDAY_SAFETY`], a tabletop grades no floor item, each runbook read finds the runbook invalidator
/// on every item, and each item holds the invalidators required by the package's run.
///
/// `ctx.packages` holds the entries [`check_gameday_catalog`] returned for the same `ctx`, or `None`
/// when that check finds the catalog's bytes absent. A caller that builds the whole report passes the
/// record's pins, items and class rows through their own checks first; `check_gamedays` relies on
/// those results.
///
/// It returns each package's `mode`, `kind`, `digest` and `blocked` reasons by id, and the open reasons
/// `gamedays` and `budgets`. Where `ctx.packages` is `None` it returns an empty package map and one
/// `budgets` reason that reports the absent catalog. The digest is [`package_digest`] of the entry with
/// the run rule and budgets of `ctx.gamedays` and `ctx.fis`. `check_gamedays` reads the budgets of
/// `ctx.gamedays` before the package checks, which hold a clause's bound to a budget id, and the
/// blocking reasons and the digests use the same budgets. A budget whose `value` is null is an
/// open `budgets` reason and blocks each package that names it.
///
/// `check_gamedays` faults if a member of the record or of a package that it reads is absent or of
/// a type the read cannot use, a condition the earlier checks reject. Each budget of
/// `ctx.gamedays` must be an object that holds `value`, and the run rule must be present; both are
/// digested as supplied, and [`check_gameday_catalog`] checks their values. Before the package
/// checks, `check_gamedays` faults if `ctx.gamedays` or its budgets are no object. At each
/// package's turn, before it holds the package to the record, it faults at the first of these, in
/// this order: the entry's id differs from the key it stands under; the id is outside
/// [`GAMEDAYS`]; the mode rule refuses the entry; the entry holds no `class`; a package rule of the
/// catalog from the class through the bindings refuses the entry; the entry names a profile and
/// [`check_fis`] refuses `ctx.fis`; a package rule from the injection through the prerequisites
/// refuses the entry; the entry's runbooks are no list of filled texts. After the package checks,
/// it faults if `ctx.gamedays` holds no run rule, if a member required by [`package_digest`] is
/// absent or of a type it cannot read, and for a package whose digest document nests deeper than
/// 988 levels, an object of two or more members counting one level below its own.
pub fn check_gamedays(record: &Object, ctx: &Context) -> Result<(Object, Object), Refusal> {
    let Some(packages) = &ctx.packages else {
        let absent = text!(
            "the game-day catalog ",
            gameday::CATALOG,
            " is absent, so no budget value is set"
        );
        let mut reasons = Object::new();
        reasons.insert("budgets", Value::Array(vec![Value::String(absent)]));
        return Ok((Object::new(), reasons));
    };
    let Some(Value::Array(listed_items)) = record.get("items") else {
        return Err(fault("the readiness record holds no list items"));
    };
    let listed_items = (listed_items.iter())
        .map(|item| object_of(item, "an item of the readiness record"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut items = BTreeMap::new();
    let mut listed = Vec::new();
    for item in &listed_items {
        let id = text_of(held(item, "id", "an item")?, "an item's id")?;
        items.insert(id, *item);
        listed.push((id, *item));
    }
    let Some(Value::Object(catalog)) = &ctx.gamedays else {
        return Err(fault("the context's game-day catalog is no object"));
    };
    let Value::Object(budgets) = held(catalog, "budgets", "the game-day catalog")? else {
        return Err(fault("the game-day catalog's budgets are no object"));
    };
    for (name, entry) in packages.iter() {
        let entry = object_of(entry, "a package")?;
        check_shape(entry, name, budgets, &ctx.fis)?;
        let mode = held(entry, "mode", "a package")?;
        let kind = kind_of(mode)?;
        let cite = text!(GAMEDAY, ":", name);
        let (grades, classes) = check_items(&listed, name, entry, &cite)?;
        check_class_rows(record, name, kind, &cite, &classes)?;
        check_floors(entry, name, mode, &items, &grades)?;
        check_invalidators(entry, name, mode, &items, &grades)?;
    }
    judged(record, catalog, budgets, &ctx.fis, packages)
}

/// `check_shape` requires the id of `entry` to equal `name`, runs [`check_package`] and the rules of
/// [`check_steps`] through the prerequisites, and requires `runbooks` to be a list of filled texts.
fn check_shape(entry: &Object, name: &Text, budgets: &Object, fis: &Value) -> Result<(), Refusal> {
    if !python::equal(member_of(entry, "id"), &Value::String(name.clone())) {
        return Err(Refusal::fault(text!(
            "the package ",
            name,
            " holds another id"
        )));
    }
    let off_shape = |refusal: Refusal| match refusal.kind() {
        hit_gate::Kind::Refused => Refusal::fault(text!(
            "the package ",
            name,
            " is off the catalog's shape: ",
            refusal.sentence()
        )),
        _ => refusal,
    };
    let profile = check_package(entry, budgets, fis).map_err(off_shape)?;
    check_steps(entry, name, profile, None).map_err(off_shape)?;
    let runbooks = held(entry, "runbooks", "a package")?;
    if !(matches!(runbooks, Value::Array(_)) && all_filled(runbooks)) {
        return Err(fault("a package's runbooks are no list of filled texts"));
    }
    Ok(())
}

fn check_items<'a>(
    listed: &[(&'a Text, &'a Object)],
    name: &Text,
    entry: &'a Object,
    cite: &Text,
) -> Result<(Vec<&'a Text>, BTreeSet<&'a Text>), Refusal> {
    let cited = Value::String(cite.clone());
    let mut citing = Vec::new();
    for (id, item) in listed {
        let source = held(item, "source", "an item")?;
        if !matches!(source, Value::Null | Value::String(_)) {
            return Err(fault("an item's source is neither null nor a text"));
        }
        if python::equal(source, &cited) {
            citing.push((*id, *item));
        }
    }
    let mut graded: Vec<&Text> = citing.iter().map(|(id, _)| *id).collect();
    graded.sort();
    let grades = text_list(held(entry, "items", "a package")?, "a package's items")?;
    let mut sorted = grades.clone();
    sorted.sort();
    required!(sorted == graded, SUBJECT; "package ", name, " grades ",
        listed_texts(sorted.iter().copied()), ", but the items citing it are ",
        listed_texts(graded.iter().copied()))?;
    let mut classes = BTreeSet::new();
    for (_, item) in &citing {
        match held(item, "class", "an item")? {
            Value::Null => {}
            Value::String(class) => {
                classes.insert(class);
            }
            _ => return Err(fault("an item's class is neither null nor a text")),
        }
    }
    let class = held(entry, "class", "a package")?;
    let classed = match class {
        Value::Null => classes.is_empty(),
        Value::String(class) => classes.contains(class),
        _ => return Err(fault("a package's class is neither null nor a text")),
    };
    required!(classed, SUBJECT; name, " names class ", python::str_of(class),
        ", but its items grade the classes ", listed_texts(classes.iter().copied()))?;
    Ok((grades, classes))
}

fn check_class_rows(
    record: &Object,
    name: &Text,
    kind: &str,
    cite: &Text,
    classes: &BTreeSet<&Text>,
) -> Result<(), Refusal> {
    let Some(Value::Object(rows)) = record.get("classes") else {
        return Err(fault("the readiness record holds no object classes"));
    };
    let cited = Value::String(cite.clone());
    let holds = |cites: &Value| match cites {
        Value::Array(cites) if cites.iter().all(|other| matches!(other, Value::String(_))) => {
            Ok(cites.iter().any(|other| python::same(other, &cited)))
        }
        _ => Err(fault("a class row's evidence cell is no list of texts")),
    };
    for (class, row) in rows.iter() {
        let evidence = object_of(
            held(object_of(row, "a class row")?, "evidence", "a class row")?,
            "a class row's evidence",
        )?;
        let mut cites_it = false;
        let mut under = false;
        for (cell, cites) in evidence.iter() {
            let holds_it = holds(cites)?;
            cites_it |= holds_it;
            under |= holds_it && *cell == kind;
        }
        let grades_it = classes.contains(class);
        required!(!cites_it || grades_it, SUBJECT; "class ", class, " cites ", cite,
            ", which grades items of ", listed_texts(classes.iter().copied()), " only")?;
        required!(!grades_it || under, SUBJECT;
            "class ", class, " holds items ", name, " grades and cites it under no ", kind, " cell")?;
    }
    Ok(())
}

/// `check_floors` refuses a bounded clause that grades a floor item, a tabletop that grades one, and
/// safety floor items other than those [`GAMEDAY_SAFETY`] fixes. [`check_shape`] has held each
/// clause of `entry` to the keys `bound`, `clause` and `items`, with `items` a list of distinct
/// texts, so the walk of a bounded clause's items reads every member.
fn check_floors(
    entry: &Object,
    name: &Text,
    mode: &Value,
    items: &BTreeMap<&Text, &Object>,
    grades: &[&Text],
) -> Result<(), Refusal> {
    let floor = |id: &Text| match held(item_of(items, id)?, "floor", "an item")? {
        floor @ (Value::Null | Value::String(_)) => Ok(floor),
        _ => Err(fault("an item's floor is neither null nor a text")),
    };
    let mut floored = BTreeSet::new();
    for clause in clause_list(held(entry, "hypothesis", "a package")?)? {
        let bounded = match held(clause, "bound", "a clause")? {
            Value::Null => false,
            Value::String(_) => true,
            _ => return Err(fault("a clause's bound is neither null nor a text")),
        };
        if !bounded {
            continue;
        }
        for id in strings(held(clause, "items", "a clause")?) {
            if !matches!(floor(id)?, Value::Null) {
                floored.insert(id);
            }
        }
    }
    required!(floored.is_empty(), SUBJECT; name, " bounds a clause that grades the floor items ",
        listed_texts(floored.iter().copied()), ": a missed budget is a gap an exception may cover")?;
    let mut unfloored = true;
    if python::equal(mode, &value("tabletop")) {
        for id in grades {
            if !matches!(floor(id)?, Value::Null) {
                unfloored = false;
                break;
            }
        }
    }
    required!(unfloored, SUBJECT; name, " is a tabletop and grades a floor item")?;
    let mut safety = Vec::new();
    for id in grades {
        if python::equal(floor(id)?, &value("safety")) {
            safety.push(*id);
        }
    }
    safety.sort();
    let fixed_safety = fixed(&GAMEDAY_SAFETY, name).unwrap_or_default();
    let matched = safety.len() == fixed_safety.len()
        && (safety.iter().zip(fixed_safety)).all(|(found, fixed)| **found == *fixed);
    required!(matched, SUBJECT; name, " holds the safety floor items ",
        listed_texts(safety.iter().copied()), ", not the items ", listed(fixed_safety.iter().copied()),
        " GAMEDAY_SAFETY fixes: no exception covers a staged safety failure")
}

fn check_invalidators(
    entry: &Object,
    name: &Text,
    mode: &Value,
    items: &BTreeMap<&Text, &Object>,
    grades: &[&Text],
) -> Result<(), Refusal> {
    let labels = |id: &Text| match held(item_of(items, id)?, "invalidators", "an item")? {
        Value::Array(labels) if labels.iter().all(|label| matches!(label, Value::String(_))) => {
            Ok(labels)
        }
        _ => Err(fault("an item's invalidators are no list of texts")),
    };
    let labelled =
        |labels: &[Value], label| labels.iter().any(|held| python::same(held, &value(label)));
    let mut unbound = Vec::new();
    for id in grades {
        if !labelled(labels(id)?, "runbook") {
            unbound.push(*id);
        }
    }
    let runbooks = held(entry, "runbooks", "a package")?;
    let oracle = object_of(held(entry, "oracle", "a package")?, "a package's oracle")?;
    let expected = text_of(
        held(oracle, "expected", "an oracle")?,
        "an oracle's expected outcome",
    )?;
    let reads_index = expected.contains(&Text::from(RUNBOOK_INDEX));
    let rehearses = python::equal(mode, &value("rehearsal")) && python::truthy(runbooks);
    let reads = [
        (
            python::equal(mode, &value("tabletop")),
            text!(name, " is a tabletop of a runbook"),
        ),
        (
            rehearses,
            text!(name, " rehearses the runbooks ", python::str_of(runbooks)),
        ),
        (
            reads_index,
            text!(name, "'s oracle reads the runbook index"),
        ),
    ];
    for (read, why) in reads {
        required!(!(read && !unbound.is_empty()), SUBJECT; why, ", and its items ",
            listed_texts(unbound.iter().copied()), " lack the runbook invalidator")?;
    }
    let injection = object_of(
        held(entry, "injection", "a package")?,
        "a package's injection",
    )?;
    let owed: &[&str] = match held(injection, "profile", "an injection")? {
        Value::Null => &["guardrail"],
        Value::String(_) => &["guardrail", "manifest"],
        _ => return Err(fault("an injection's profile is neither null nor a text")),
    };
    let mut unlabeled = Vec::new();
    for id in grades {
        let labels = labels(id)?;
        if !owed.iter().all(|label| labelled(labels, label)) {
            unlabeled.push(*id);
        }
    }
    required!(unlabeled.is_empty(), SUBJECT; name, " items ", listed_texts(unlabeled.iter().copied()),
        " lack the invalidators ", listed(owed.iter().copied()), " of a package's run")
}

/// `judged` returns each package's blocking reasons and digest, then the open reasons; its caller has
/// passed every package through the rules of [`check_gamedays`]. `catalog` is the context's game-day
/// catalog and `budgets` its budgets.
fn judged(
    record: &Object,
    catalog: &Object,
    budgets: &Object,
    fis: &Value,
    packages: &Object,
) -> Result<(Object, Object), Refusal> {
    let rule = held(catalog, "run_rule", "the game-day catalog")?;
    let mut blocked = Vec::new();
    for (_, entry) in packages.iter() {
        blocked.push(blocking(object_of(entry, "a package")?, budgets)?);
    }
    let Some(Value::Object(pins)) = record.get("pins") else {
        return Err(fault("the readiness record holds no object pins"));
    };
    let mut open_packages = Vec::new();
    for ((name, _), reasons) in packages.iter().zip(&blocked) {
        open_packages.extend(
            reasons
                .iter()
                .map(|why| Value::String(text!(name, " is blocked: ", why))),
        );
    }
    let mut open_budgets = Vec::new();
    match held(pins, PIN, "the pin map")? {
        Value::Null => open_budgets.push(value(
            "pin gamedays_sha256 is null, so the record pins no budget value",
        )),
        Value::String(_) => {}
        _ => return Err(fault("the pin gamedays_sha256 is neither null nor a text")),
    }
    for (budget, amount) in budgets.iter() {
        if matches!(amount_of(amount)?, Value::Null) {
            open_budgets.push(Value::String(text!("budget ", budget, " is null")));
        }
    }
    let mut reasons = Object::new();
    reasons.insert("gamedays", Value::Array(open_packages));
    reasons.insert("budgets", Value::Array(open_budgets));
    let mut judged = Object::new();
    for ((name, entry), held_reasons) in packages.iter().zip(blocked) {
        let entry = object_of(entry, "a package")?;
        let mode = held(entry, "mode", "a package")?;
        let mut package = Object::new();
        package.insert("mode", mode.clone());
        package.insert("kind", value(kind_of(mode)?));
        package.insert(
            "digest",
            value(&digest_of(entry, name, rule, budgets, fis)?),
        );
        package.insert(
            "blocked",
            Value::Array(held_reasons.into_iter().map(Value::String).collect()),
        );
        judged.insert(name.clone(), Value::Object(package));
    }
    Ok((judged, reasons))
}

/// `blocking` lists the prerequisites of `entry` that hold [`TBD`], a reason where a tabletop lists no
/// runbook, and one reason for each null budget its clauses name, each budget once, in the clauses'
/// order.
fn blocking(entry: &Object, budgets: &Object) -> Result<Vec<Text>, Refusal> {
    let marked = Text::from(TBD);
    let mut blocked: Vec<Text> = text_list(
        held(entry, "prerequisites", "a package")?,
        "a package's prerequisites",
    )?
    .into_iter()
    .filter(|prerequisite| prerequisite.contains(&marked))
    .cloned()
    .collect();
    let tabletop = python::equal(held(entry, "mode", "a package")?, &value("tabletop"));
    if tabletop && !python::truthy(held(entry, "runbooks", "a package")?) {
        blocked.push(Text::from("it names no runbook to walk"));
    }
    let mut bounds: Vec<&Text> = Vec::new();
    for clause in clause_list(held(entry, "hypothesis", "a package")?)? {
        match held(clause, "bound", "a clause")? {
            Value::Null => {}
            Value::String(bound) if !bounds.contains(&bound) => bounds.push(bound),
            Value::String(_) => {}
            _ => return Err(fault("a clause's bound is neither null nor a text")),
        }
    }
    for bound in bounds {
        let Some(budget) = budgets.get_text(bound) else {
            return Err(Refusal::fault(text!(
                "the game-day catalog's budgets hold no member ",
                bound
            )));
        };
        if matches!(amount_of(budget)?, Value::Null) {
            blocked.push(text!("budget ", bound, " is null"));
        }
    }
    Ok(blocked)
}

fn digest_of(
    entry: &Object,
    name: &Text,
    rule: &Value,
    budgets: &Object,
    fis: &Value,
) -> Result<String, Refusal> {
    if document_depth(entry, rule, budgets, fis) > DIGEST_DEPTH {
        return Err(Refusal::fault(text!(
            "the digest document of ",
            name,
            " nests deeper than ",
            DIGEST_DEPTH,
            " levels"
        )));
    }
    package_digest(entry, rule, budgets, fis)
        .map_err(|unfound| Refusal::fault(text!("the digest of ", name, ": ", unfound.to_string())))
}

/// `document_depth` returns the nesting depth of the document [`package_digest`] hashes for `entry`.
/// The entry, the run rule, the budget collection and the profile part sit one level below the
/// document, and each budget a clause names sits one level below the collection. A truthy object
/// profile row counts with the manifest parts its digest reads, any other row by its own depth, and
/// every other member [`package_digest`] cannot read counts as a scalar.
fn document_depth(entry: &Object, rule: &Value, budgets: &Object, fis: &Value) -> usize {
    let named = |table: Option<&Value>, key: Option<&Value>| match (table, key) {
        (Some(Value::Object(table)), Some(Value::String(key))) => {
            table.get_text(key).map_or(0, depth)
        }
        _ => 0,
    };
    let clauses: &[Value] = match entry.get("hypothesis") {
        Some(Value::Array(clauses)) => clauses,
        _ => &[],
    };
    let mut named_bounds = BTreeSet::new();
    for clause in clauses {
        if let Value::Object(clause) = clause
            && let Some(Value::String(bound)) = clause.get("bound")
        {
            named_bounds.insert(bound);
        }
    }
    let used = (named_bounds.into_iter())
        .map(|bound| budgets.get_text(bound).map_or(0, depth))
        .max()
        .map_or(1, |deepest| deepest + 1);
    let fis = match fis {
        Value::Object(fis) => Some(fis),
        _ => None,
    };
    let field = |key: &str| fis.and_then(|fis| fis.get(key));
    let profile = match entry.get("injection") {
        Some(Value::Object(injection)) => injection.get("profile"),
        _ => None,
    };
    let row = match (field("profiles"), profile) {
        (Some(Value::Object(table)), Some(Value::String(key))) => table.get_text(key),
        _ => None,
    };
    let profile_part = match row {
        Some(row @ Value::Object(fields)) if python::truthy(row) => {
            let eligible = named(field("eligible_types"), fields.get("action"));
            let read = |key| field(key).map_or(0, depth);
            let parts = [
                depth(row),
                eligible,
                read("production_timeout_io_us"),
                read("bounds"),
            ];
            1 + parts.into_iter().max().unwrap_or_default()
        }
        row => row.map_or(0, depth),
    };
    let retained = (entry.iter())
        .filter(|(key, _)| *key != "judge")
        .map(|(_, member)| depth(member))
        .max()
        .unwrap_or_default();
    let parts = [1 + retained, depth(rule), used, profile_part];
    1 + parts.into_iter().max().unwrap_or_default()
}

/// `depth` returns the deepest nesting of arrays and objects in `value`, counting a scalar as 0. An
/// object of two or more members counts one level below its own, where the encoder compares its
/// keys as it sorts them. The walk stores pending members on the heap.
fn depth(value: &Value) -> usize {
    let mut deepest = 0;
    let mut open = vec![(value, 1)];
    while let Some((value, level)) = open.pop() {
        match value {
            Value::Array(members) => {
                deepest = deepest.max(level);
                open.extend(members.iter().map(|member| (member, level + 1)));
            }
            Value::Object(members) => {
                deepest = deepest.max(level + usize::from(members.len() > 1));
                open.extend(members.iter().map(|(_, member)| (member, level + 1)));
            }
            _ => {}
        }
    }
    deepest
}

fn fault(words: &str) -> Refusal {
    Refusal::fault(Text::from(words))
}

fn held<'a>(object: &'a Object, key: &str, what: &str) -> Result<&'a Value, Refusal> {
    (object.get(key)).ok_or_else(|| Refusal::fault(text!(what, " holds no member ", key)))
}

fn object_of<'a>(value: &'a Value, what: &str) -> Result<&'a Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(Refusal::fault(text!(what, " is no object"))),
    }
}

fn text_of<'a>(value: &'a Value, what: &str) -> Result<&'a Text, Refusal> {
    match value {
        Value::String(text) => Ok(text),
        _ => Err(Refusal::fault(text!(what, " is no text"))),
    }
}

fn text_list<'a>(value: &'a Value, what: &str) -> Result<Vec<&'a Text>, Refusal> {
    let Value::Array(members) = value else {
        return Err(Refusal::fault(text!(what, " are no list")));
    };
    (members.iter())
        .map(|member| match member {
            Value::String(text) => Ok(text),
            _ => Err(Refusal::fault(text!("a member of ", what, " is no text"))),
        })
        .collect()
}

fn clause_list(value: &Value) -> Result<Vec<&Object>, Refusal> {
    let Value::Array(clauses) = value else {
        return Err(fault("a package's hypothesis is no list"));
    };
    clauses
        .iter()
        .map(|clause| object_of(clause, "a clause"))
        .collect()
}

fn item_of<'a>(items: &BTreeMap<&Text, &'a Object>, id: &Text) -> Result<&'a Object, Refusal> {
    (items.get(id).copied())
        .ok_or_else(|| Refusal::fault(text!("the readiness record holds no item ", id)))
}

fn kind_of(mode: &Value) -> Result<&'static str, Refusal> {
    let kind = match mode {
        Value::String(mode) => fixed(&MODE_KINDS, mode),
        _ => None,
    };
    kind.ok_or_else(|| fault("a package's mode is none of the modes of a kind"))
}

fn amount_of(budget: &Value) -> Result<&Value, Refusal> {
    match budget {
        Value::Object(budget) => held(budget, "value", "a budget"),
        _ => Err(fault("a budget is no object")),
    }
}

#[cfg(test)]
#[path = "gamedays_tests.rs"]
mod tests;
