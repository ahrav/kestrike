//! The test inventory names what each lane's listing and run must hold: the Loom modules, the crates
//! with their targets and required witnesses, the interpreter's selections, the guest lane's entry, the
//! sanitized lane's entry and the qualified lanes with their rows. [`check_inventory`] gives the first
//! reason a document breaks that schema, [`declare`] adds to a checked document the ignores the registry
//! holds for it and the controls the obligation catalog cites, and [`load_inventory`] reads the three
//! files through [`read`] and returns the declared inventory.
//!
//! [`check_inventory`] reads each member in a fixed order and stops at the first that breaks its rule.
//! A row's `witnesses`, `bound` and `member` are regular expressions where [`Pattern::compile`] takes
//! them. [`check_inventory`] rejects an expression outside that grammar, a string that holds a lone
//! surrogate and a value that is no string. A qualified test lane whose `crate` is a list or a map is
//! a fault, because a map of crates has string keys.
//!
//! [`declare`] takes a document that [`check_inventory`] passes and leaves it unchanged. It returns a
//! copy in which each Loom module, the `miri` cfg, each crate and the `asan` entry hold an `ignored`
//! member: [`declare`] appends a missing `ignored` member and replaces an existing one in place. In
//! the copy each required target that names a catalog job lists, behind its own tests, the tests that
//! job's records cite, each once in the order the records cite them, without those another required
//! target of its scope lists and those the registry ignores for it. For the required target of an
//! ordinary crate that names the `workspace` job, a cited test that a required target of another
//! ordinary crate lists belongs to that crate and target and stays out as well; [`declare`] refuses
//! one that a second required target lists too, and refuses a test that two required targets of
//! the other crates both list, cited or not. A target that names another job, and a target of the
//! `asan` entry, take no part in that rule: a cited test that an ordinary crate lists stays in
//! their lists. A document of another shape is a
//! fault that names the member and the value's type. [`declare`] reads the catalog when a required
//! target names a job. In that case, [`declare`] reports a fault if the catalog is not a map or its
//! `records` value is a number, a boolean or null, and refuses the catalog at its first record that
//! [`check_shape`] fails, before it reads a member of a record: a job's tests are the tests of
//! records the receipt verifier's admission also takes. A `records` map with a key and a `records`
//! string with a character are refused at record 0, the first key or character.
//!
//! [`load_inventory`] holds the inventory's and the catalog's texts to [`MAX_REGISTRY_DEPTH`] levels of
//! nesting, the bound of the registry's load, and returns a fault past it. A text that is no JSON is an
//! unreadable document whose reason ends in the words of [`json::Error`]. [`python::repr`] formats the
//! lists of names in a reason and preserves a code point that Unicode 13.0 leaves unassigned.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use super::input::read;
use super::lane::{selection_of, unbuilt};
use super::pattern::Pattern;
#[cfg(doc)]
use super::registry::load_registry;
use super::registry::{Key, MAX_REGISTRY_DEPTH, Registry, depth, registry_through, revision_like};
use super::summaries::{Error, INVENTORY_MISMATCH, Refusal, TOOL_FAILURE};
use crate::json::{self, Integer, Object, Value};
use crate::python;
use crate::text::{Piece, Text, text};
use crate::verify_receipts::{check_shape, unlisted};

/// The kinds a test row of a qualified lane can take.
pub const TEST_KINDS: [&str; 4] = ["campaign", "search", "cohort", "isa"];

/// A fuzz lane holds one row per target.
pub const FUZZ_TARGETS: [&str; 4] = ["frame", "campaign", "record", "wire"];

/// The architectures an `isa` lane can name under `arch` and a target's witnesses under `unbuilt`.
pub const ISA_ARCHES: [&str; 2] = ["x86_64", "aarch64"];

/// The ids of the rows whose run lines a fleet judge reads. Such a row declares `members` and a
/// `member` expression whatever its kind.
pub const FLEET_JUDGE_IDS: [&str; 5] = [
    "fleet-scenarios",
    "fleet-cycles",
    "fleet-cycles-delay",
    "fleet-cycles-errors",
    "fleet-cycles-reconcilers",
];

/// The id of the row that carries the `judged` and `hostile` tables.
const FLEET_SCENARIOS: &str = "fleet-scenarios";

/// The sanitized lane's entry.
const ASAN: &str = "asan";

/// The catalog job whose records may cite a test that a required target of another crate lists:
/// its holder leaves such a test to that target. A holder of every other job takes each test its
/// records cite, less the ones another target of its own crate lists and the ones its target
/// ignores.
pub(crate) const WORKSPACE: &str = "workspace";

/// Each cfg that selects exact ignored tests of one target of one crate, with the entry it judges.
const SCOPED: [(&str, &str); 1] = [("qemu", "qemu")];

const TIERS: [&str; 2] = ["pr", "nightly"];
const LACKS: &str = "it lacks the baseline and the loom, ordinary and miri cfgs";
const BASELINE: &str = "the baseline must be a 40-digit lowercase hexadecimal revision";
const MAPS: &str = "the loom and ordinary cfgs must be maps";
const MIRI: &str = "the miri cfg needs a crate, a target and a nonempty unique tests list";
const SWEEP: &str =
    "the miri_sweep entry needs a nonempty unique tests list and a positive seed count";
const SCOPED_NEEDS: &str = " entry needs a crate, a target and a nonempty unique tests list";
const ASAN_TARGETS: &str = "the asan entry needs a nonempty unique targets list";
const REQUIRED_NEEDS: &str =
    " needs nonempty unique required modules and tests lists for a declared target, not ";
const FLEET_TABLE: &str = " needs a judged table of unique scenarios and the hostile outcomes, verdicts and situation names of other scenarios, the two holding exactly the scenarios its members name";

/// `names` returns the items of a list of strings that holds no string twice, and `None` for every
/// other value.
fn names(value: Option<&Value>) -> Option<Vec<&Text>> {
    let Some(Value::Array(items)) = value else {
        return None;
    };
    let mut names = Vec::with_capacity(items.len());
    for item in items {
        let Value::String(name) = item else {
            return None;
        };
        names.push(name);
    }
    let unique: HashSet<&Text> = names.iter().copied().collect();
    (unique.len() == names.len()).then_some(names)
}

fn at_least(value: Option<&Value>, least: u64) -> bool {
    matches!(value, Some(Value::Integer(found)) if *found >= Integer::from(least))
}

fn one_of(value: Option<&Value>, names: &[&str]) -> bool {
    matches!(value, Some(Value::String(found)) if names.iter().any(|name| *found == *name))
}

fn is_string(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::String(_)))
}

fn listed<'a>(names: impl IntoIterator<Item = &'a Text>) -> String {
    let names = names.into_iter().cloned().map(Value::String).collect();
    python::repr(&Value::Array(names))
}

fn constants(names: &[&str]) -> String {
    let names: Vec<Text> = names.iter().copied().map(Text::from).collect();
    listed(&names)
}

fn refused(code: i32, reason: Text) -> Error {
    Error::Refused(Refusal::new(code, reason))
}

fn compiled(value: Option<&Value>) -> Option<Pattern> {
    let Some(Value::String(text)) = value else {
        return None;
    };
    Pattern::compile(text.to_str()?).ok()
}

/// `witnesses_hold` checks one target's witnesses under a `required` map: a map with `modules`, a
/// nonempty list of unique names, and `tests`, a list of unique names. The only optional keys are
/// `catalog`, a string, and `unbuilt`, a map from an architecture of [`ISA_ARCHES`] to a nonempty list
/// of unique names.
fn witnesses_hold(witnesses: &Value) -> bool {
    let Value::Object(witnesses) = witnesses else {
        return false;
    };
    let known = witnesses.iter().all(|(key, _)| {
        ["modules", "tests", "catalog", "unbuilt"]
            .iter()
            .any(|name| *key == *name)
    });
    let unbuilt = match witnesses.get("unbuilt") {
        None => true,
        Some(Value::Object(unbuilt)) => unbuilt.iter().all(|(arch, modules)| {
            ISA_ARCHES.iter().any(|name| *arch == *name)
                && names(Some(modules)).is_some_and(|modules| !modules.is_empty())
        }),
        Some(_) => false,
    };
    known
        && names(witnesses.get("modules")).is_some_and(|modules| !modules.is_empty())
        && names(witnesses.get("tests")).is_some()
        && matches!(witnesses.get("catalog"), None | Some(Value::String(_)))
        && unbuilt
}

fn anchored(witnesses: &Value) -> bool {
    let Value::Object(witnesses) = witnesses else {
        return false;
    };
    matches!(witnesses.get("tests"), Some(Value::Array(tests)) if !tests.is_empty())
        || witnesses.get("catalog").is_some_and(python::truthy)
}

/// `check_required` reports the first validation error. If present, `required` must be a map. Each
/// key of the map must belong to `targets`, and each target's witnesses must satisfy
/// [`witnesses_hold`]. With `anchors`, each target's witnesses name a test or a catalog job.
fn check_required(
    scope: &Text,
    declared: &Object,
    targets: &[&Text],
    anchors: bool,
) -> Option<Text> {
    let required = match declared.get("required") {
        None => return None,
        Some(Value::Object(required)) => required,
        Some(_) => return Some(text!(scope, " needs a required map")),
    };
    for (target, witnesses) in required.iter() {
        if !targets.contains(&target) || !witnesses_hold(witnesses) {
            return Some(text!(scope, REQUIRED_NEEDS, target));
        }
        if anchors && !anchored(witnesses) {
            let needs = " needs required tests or a catalog job for ";
            return Some(text!(scope, needs, target));
        }
    }
    None
}

/// `check_asan` reports the first validation error. It first requires an `asan` map whose `targets`
/// form a nonempty list of unique names. `check_asan` then lists all targets missing from `owners`,
/// reports the first error in `asan.required`, or lists all targets missing from `asan.required`, in
/// that order.
fn check_asan(inventory: &Object, owners: &HashMap<&Text, &Text>) -> Option<Text> {
    let asan = match inventory.get(ASAN) {
        Some(Value::Object(asan)) => asan,
        _ => return Some(Text::from(ASAN_TARGETS)),
    };
    let targets = match names(asan.get("targets")) {
        Some(targets) if !targets.is_empty() => targets,
        _ => return Some(Text::from(ASAN_TARGETS)),
    };
    let outside: BTreeSet<&Text> = targets
        .iter()
        .copied()
        .filter(|target| !owners.contains_key(target))
        .collect();
    if !outside.is_empty() {
        let names = "the asan entry names targets outside the ordinary crates: ";
        return Some(text!(names, listed(outside)));
    }
    if let Some(problem) = check_required(&Text::from("the asan entry"), asan, &targets, false) {
        return Some(problem);
    }
    let required = match asan.get("required") {
        Some(Value::Object(required)) => Some(required),
        _ => None,
    };
    let unrequired: BTreeSet<&Text> = targets
        .iter()
        .copied()
        .filter(|target| !required.is_some_and(|required| required.get_text(target).is_some()))
        .collect();
    if !unrequired.is_empty() {
        let requires = "the asan entry requires no witnesses of its targets ";
        return Some(text!(requires, listed(unrequired)));
    }
    None
}

fn verdict_names(value: Option<&Value>) -> bool {
    let worded = |name: &&Text| {
        let mut words = name.as_bytes().split(|byte| *byte == b' ');
        words.all(|word| !word.is_empty() && word.iter().all(u8::is_ascii_lowercase))
    };
    names(value).is_some_and(|names| !names.is_empty() && names.iter().all(worded))
}

/// `situation_names` holds for a list of situation names, each one or more of the characters
/// `[a-z0-9-]`, as the situations line writes a name. A name that stands twice in one list passes this
/// rule and fails the sample run: the sample's run line names it once, as a run reaches it, behind the
/// count of the list's places, and the judge holds a run line to as many names as it counts.
fn situation_names(value: Option<&Value>) -> bool {
    let lettered = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-';
    let formed = |name: &Value| matches!(name, Value::String(name) if !name.is_empty() && name.as_bytes().iter().all(lettered));
    matches!(value, Some(Value::Array(names)) if names.iter().all(formed))
}

fn hostile_outcome(outcome: &Value) -> bool {
    let Value::Object(outcome) = outcome else {
        return false;
    };
    matches!(outcome.get("profile"), Some(Value::String(profile)) if *profile != "legal")
        && matches!(outcome.get("credit"), Some(Value::String(credit)) if !credit.is_empty())
        && verdict_names(outcome.get("verdicts"))
        && situation_names(outcome.get("situations"))
}

fn fleet_table_holds(row: &Object, members: &[&Text]) -> bool {
    let Some(Value::Array(groups)) = row.get("judged") else {
        return false;
    };
    let mut scenarios = Vec::new();
    for group in groups {
        let Value::Object(group) = group else {
            return false;
        };
        let Some(named) = names(group.get("scenarios")) else {
            return false;
        };
        if !verdict_names(group.get("verdicts")) || !situation_names(group.get("situations")) {
            return false;
        }
        scenarios.extend(named);
    }
    let mut listed: HashSet<&[u8]> = scenarios.iter().map(|name| name.as_bytes()).collect();
    let Some(Value::Object(hostile)) = row.get("hostile") else {
        return false;
    };
    if groups.is_empty() || listed.len() != scenarios.len() || hostile.is_empty() {
        return false;
    }
    if hostile
        .iter()
        .any(|(name, _)| listed.contains(name.as_bytes()))
    {
        return false;
    }
    listed.extend(hostile.iter().map(|(name, _)| name.as_bytes()));
    let named: HashSet<&[u8]> = members.iter().map(|member| scenario_of(member)).collect();
    listed == named && hostile.iter().all(|(_, outcome)| hostile_outcome(outcome))
}

/// `scenario_of` is the scenario a member of the `fleet-scenarios` row names: the member's bytes ahead
/// of its last ` root `, or the whole member without one.
pub(super) fn scenario_of(member: &Text) -> &[u8] {
    let (bytes, root) = (member.as_bytes(), b" root ");
    let cut = bytes.windows(root.len()).rposition(|window| window == root);
    &bytes[..cut.unwrap_or(bytes.len())]
}

fn check_row(row: &Value, fuzz: bool) -> Option<Text> {
    let id = match row {
        Value::Object(object) => object.get("id"),
        other => Some(other),
    };
    let (Value::Object(row), Some(Value::String(name))) = (row, id) else {
        let shown = id.map_or_else(|| "None".to_owned(), python::repr);
        return Some(text!("qualified row ", shown, " needs an id"));
    };
    if fuzz {
        let good = one_of(row.get("target"), &FUZZ_TARGETS)
            && at_least(row.get("seconds"), 1)
            && at_least(row.get("executions"), 1);
        let needs = ", positive seconds and positive executions";
        let targets = constants(&FUZZ_TARGETS);
        return (!good).then(|| text!("fuzz row ", name, " needs a target of ", targets, needs));
    }
    let kind = row.get("kind");
    let tested = names(row.get("tests")).is_some_and(|tests| !tests.is_empty());
    if !one_of(kind, &TEST_KINDS) || !tested {
        let kinds = constants(&TEST_KINDS);
        let needs = " and a unique tests list";
        return Some(text!("row ", name, " needs a kind of ", kinds, needs));
    }
    let empty = Value::String(Text::new());
    let witnesses = match row.get("witnesses") {
        None => Some(&[][..]),
        Some(Value::Array(witnesses)) => Some(witnesses.as_slice()),
        Some(_) => None,
    };
    let expressions = witnesses.filter(|witnesses| {
        let bound = row.get("bound").unwrap_or(&empty);
        let mut patterns = witnesses.iter().chain([bound]);
        patterns.all(|pattern| compiled(Some(pattern)).is_some())
    });
    let Some(witnesses) = expressions else {
        let needs = " needs regular expressions for its witnesses and bound";
        return Some(text!("row ", name, needs));
    };
    if one_of(kind, &["search"]) && row.get("bound").is_none() {
        return Some(text!("search row ", name, " needs a bound"));
    }
    let judged = FLEET_JUDGE_IDS.iter().any(|id| *name == *id);
    let membered = row.get("members").is_some() || row.get("member").is_some();
    if !membered && !one_of(kind, &["cohort"]) && !judged {
        let needs = " needs a witness or members";
        return witnesses.is_empty().then(|| text!("row ", name, needs));
    }
    let members = match names(row.get("members")) {
        Some(members) if !members.is_empty() => members,
        _ => return Some(text!("row ", name, " needs unique members")),
    };
    if compiled(row.get("member")).is_none_or(|member| member.groups() != 1) {
        let needs = " needs a member expression with one group";
        return Some(text!("row ", name, needs));
    }
    if row.get("seeds").is_some() && !at_least(row.get("seeds"), 1) {
        return Some(text!("row ", name, " needs positive seeds"));
    }
    if *name == FLEET_SCENARIOS && !fleet_table_holds(row, &members) {
        return Some(text!("row ", name, FLEET_TABLE));
    }
    None
}

fn repeated<'a>(names: impl IntoIterator<Item = &'a Text>) -> BTreeSet<&'a Text> {
    let (mut seen, mut repeated) = (HashSet::new(), BTreeSet::new());
    for name in names {
        if !seen.insert(name) {
            repeated.insert(name);
        }
    }
    repeated
}

fn targets_of<'a>(ordinary: &'a Object, name: &Text) -> Option<Vec<&'a Text>> {
    match ordinary.get_text(name) {
        Some(Value::Object(declared)) => names(declared.get("targets")),
        _ => None,
    }
}

fn check_qualified(inventory: &Object, ordinary: &Object) -> Result<Option<Text>, Error> {
    let lanes = match inventory.get("qualified") {
        Some(Value::Object(lanes)) if !lanes.is_empty() => lanes,
        _ => return Ok(Some(Text::from("the qualified entry needs a map of lanes"))),
    };
    let mut ids = Vec::new();
    for (lane, value) in lanes.iter() {
        let rows = match value {
            Value::Object(declared) if one_of(declared.get("tier"), &TIERS) => {
                match declared.get("rows") {
                    Some(Value::Array(rows)) if !rows.is_empty() => Some((declared, rows)),
                    _ => None,
                }
            }
            _ => None,
        };
        let Some((declared, rows)) = rows else {
            let needs = " needs a tier of pr or nightly and rows";
            return Ok(Some(text!("qualified lane ", lane, needs)));
        };
        let fuzz = declared.get("target").is_none();
        if let Some(problem) = rows.iter().find_map(|row| check_row(row, fuzz)) {
            return Ok(Some(problem));
        }
        let member = |key: &'static str| {
            rows.iter().filter_map(move |row| match row {
                Value::Object(row) => match row.get(key) {
                    Some(Value::String(name)) => Some(name),
                    _ => None,
                },
                _ => None,
            })
        };
        ids.extend(member("id"));
        let selection = if fuzz {
            member("target").cloned().collect()
        } else {
            selection_of(value)?
        };
        let twice = repeated(&selection);
        if !twice.is_empty() {
            let names = listed(twice);
            let rows = " in more than one row";
            return Ok(Some(text!("qualified lane ", lane, " names ", names, rows)));
        }
        if fuzz {
            let mut targets: Vec<&Text> = selection.iter().collect();
            targets.sort_unstable();
            let mut all = FUZZ_TARGETS;
            all.sort_unstable();
            if targets.len() != all.len() || targets.iter().zip(all).any(|(a, b)| **a != b) {
                let needs = " needs one row for each target of ";
                let targets = constants(&FUZZ_TARGETS);
                return Ok(Some(text!("fuzz lane ", lane, needs, targets)));
            }
            continue;
        }
        let targets = match declared.get("crate") {
            Some(Value::String(name)) => targets_of(ordinary, name),
            Some(key @ (Value::Array(_) | Value::Object(_))) => {
                let kind = python::type_name(key);
                let words = text!("qualified lane ", lane, " names a crate of type ", kind);
                return Err(Error::Fault(text!(words, ", which is no key of a map")));
            }
            _ => None,
        };
        let target = declared.get("target");
        let placed = targets.is_some_and(
            |targets| matches!(target, Some(Value::String(target)) if targets.contains(&target)),
        );
        if !placed || !matches!(declared.get("ignored"), Some(Value::Bool(_))) {
            let needs = " needs a crate, one of its targets and an ignored flag";
            return Ok(Some(text!("qualified lane ", lane, needs)));
        }
        let isa =
            |row: &Value| matches!(row, Value::Object(row) if one_of(row.get("kind"), &["isa"]));
        let featured = names(declared.get("features")).is_some_and(|names| !names.is_empty());
        let whole = rows.iter().all(isa) && one_of(declared.get("arch"), &ISA_ARCHES) && featured;
        if rows.iter().any(isa) && !whole {
            let arches = constants(&ISA_ARCHES);
            let words = text!(" of isa rows needs only isa rows, an arch of ", arches);
            let needs = text!(words, " and unique features");
            return Ok(Some(text!("qualified lane ", lane, needs)));
        }
    }
    let twice = repeated(ids);
    Ok((!twice.is_empty()).then(|| text!("qualified row ids ", listed(twice), " repeat")))
}

/// `scoped` returns `(entry, owner, target)` when `entry` is a map with a string `crate`, a string
/// `target` and `tests`, a nonempty list of unique names.
fn scoped(value: Option<&Value>) -> Option<(&Object, &Text, &Text)> {
    let Some(Value::Object(entry)) = value else {
        return None;
    };
    let (Some(Value::String(owner)), Some(Value::String(target))) =
        (entry.get("crate"), entry.get("target"))
    else {
        return None;
    };
    let tested = names(entry.get("tests")).is_some_and(|tests| !tests.is_empty());
    tested.then_some((entry, owner, target))
}

/// `check_inventory` returns the first reason `inventory` breaks the schema, or `None`. The checks
/// run in this order: the presence of `baseline`, `loom`, `ordinary` and `miri`; the baseline's form;
/// `loom` and `ordinary` as maps; each Loom module; the `miri` cfg; the `miri_sweep` entry; the `qemu`
/// entry's form; each crate with its targets, its `required` map, its `unit_tests` and its catalog
/// jobs; an `ignored` member of the `miri` cfg, a Loom module or a crate; the `qemu` entry's target
/// among its crate's targets; the `qualified` map, lane by lane and row by row, and last its row ids;
/// and the `asan` entry.
///
/// # Errors
///
/// `check_inventory` returns [`Error::Fault`] when a qualified test lane's `crate` is a list or map
/// and its tier, rows and selection pass their checks.
pub fn check_inventory(inventory: &Value) -> Result<Option<Text>, Error> {
    let problem = |words: Text| Ok(Some(words));
    let Value::Object(top) = inventory else {
        return problem(Text::from(LACKS));
    };
    let (Some(baseline), Some(loom), Some(ordinary), Some(miri)) = (
        top.get("baseline"),
        top.get("loom"),
        top.get("ordinary"),
        top.get("miri"),
    ) else {
        return problem(Text::from(LACKS));
    };
    if !matches!(baseline, Value::String(revision) if revision_like(revision)) {
        return problem(Text::from(BASELINE));
    }
    let (Value::Object(loom), Value::Object(ordinary)) = (loom, ordinary) else {
        return problem(Text::from(MAPS));
    };
    for (module, declared) in loom.iter() {
        let good = matches!(declared, Value::Object(declared)
            if is_string(declared.get("target")) && names(declared.get("tests")).is_some());
        if !good {
            let needs = " needs a target and a unique tests list";
            return problem(text!("loom module ", module, needs));
        }
    }
    let Some((miri, ..)) = scoped(Some(miri)) else {
        return problem(Text::from(MIRI));
    };
    let swept = matches!(top.get("miri_sweep"), Some(Value::Object(sweep))
        if names(sweep.get("tests")).is_some_and(|tests| !tests.is_empty())
            && at_least(sweep.get("seeds"), 1));
    if !swept {
        return problem(Text::from(SWEEP));
    }
    for (_, entry) in SCOPED {
        if scoped(top.get(entry)).is_none() {
            return problem(text!("the ", entry, SCOPED_NEEDS));
        }
    }
    let mut owners: HashMap<&Text, &Text> = HashMap::new();
    let mut jobs: HashMap<&Text, &Text> = HashMap::new();
    for (name, declared) in ordinary.iter() {
        let targets = match declared {
            Value::Object(declared) => {
                names(declared.get("targets")).map(|names| (declared, names))
            }
            _ => None,
        };
        let Some((declared, targets)) = targets else {
            return problem(text!("crate ", name, " needs a targets list"));
        };
        for target in &targets {
            if let Some(owner) = owners.insert(target, name) {
                let words = text!("target ", target, " is declared by crates ", owner);
                return problem(text!(words, " and ", name));
            }
        }
        let scope = text!("crate ", name);
        if let Some(found) = check_required(&scope, declared, &targets, true) {
            return problem(found);
        }
        let shared = match declared.get("unit_tests") {
            None | Some(Value::Null) => true,
            shared => names(shared).is_some_and(|shared| {
                shared.len() >= 2 && shared.iter().all(|name| targets.contains(name))
            }),
        };
        if !shared {
            let needs =
                " needs two or more of its targets as the unit_tests that share its module tree";
            return problem(text!(scope, needs));
        }
        let Some(Value::Object(required)) = declared.get("required") else {
            continue;
        };
        for (target, witnesses) in required.iter() {
            let Value::Object(witnesses) = witnesses else {
                continue;
            };
            let Some(Value::String(job)) = witnesses.get("catalog") else {
                continue;
            };
            if job.is_empty() {
                continue;
            }
            if let Some(holder) = jobs.insert(job, target) {
                let words = text!("targets ", holder, " and ", target);
                return problem(text!(words, " both hold the catalog's ", job, " tests"));
            }
        }
    }
    ignores_then_lanes(top, loom, ordinary, miri, &owners)
}

fn ignores_then_lanes(
    top: &Object,
    loom: &Object,
    ordinary: &Object,
    miri: &Object,
    owners: &HashMap<&Text, &Text>,
) -> Result<Option<Text>, Error> {
    let ignores =
        |value: &Value| matches!(value, Value::Object(map) if map.get("ignored").is_some());
    let mut ignoring = Vec::new();
    if miri.get("ignored").is_some() {
        ignoring.push(Text::from("ignored"));
    }
    for (module, declared) in loom.iter() {
        if ignores(declared) {
            ignoring.push(text!("loom ", module));
        }
    }
    for (name, declared) in ordinary.iter() {
        if ignores(declared) {
            ignoring.push(text!("crate ", name));
        }
    }
    if !ignoring.is_empty() {
        let declare = " declare ignores; the registry declares every ignore";
        return Ok(Some(text!(Text::join(", ", &ignoring), declare)));
    }
    for (_, entry) in SCOPED {
        let Some((_, owner, target)) = scoped(top.get(entry)) else {
            return Ok(Some(text!("the ", entry, SCOPED_NEEDS)));
        };
        if !targets_of(ordinary, owner).is_some_and(|targets| targets.contains(&target)) {
            let words = text!("the ", entry, " entry names target ", target);
            return Ok(Some(text!(words, " outside crate ", owner)));
        }
    }
    if let Some(problem) = check_qualified(top, ordinary)? {
        return Ok(Some(problem));
    }
    Ok(check_asan(top, owners))
}

fn unread(place: impl Piece, wanted: &str, found: Option<&Value>) -> Error {
    let found = found.map_or("absent", python::type_name);
    Error::Fault(text!(
        place,
        " is ",
        found,
        " where a declaration reads ",
        wanted
    ))
}

fn map(value: Option<&Value>, place: impl Piece) -> Result<&Object, Error> {
    match value {
        Some(Value::Object(object)) => Ok(object),
        other => Err(unread(place, "a map", other)),
    }
}

fn string(value: Option<&Value>, place: impl Piece) -> Result<&Text, Error> {
    match value {
        Some(Value::String(text)) => Ok(text),
        other => Err(unread(place, "a string", other)),
    }
}

fn strings(value: Option<&Value>, place: impl Piece) -> Result<Vec<&Text>, Error> {
    let Some(Value::Array(items)) = value else {
        return Err(unread(place, "a list of strings", value));
    };
    let mut names = Vec::with_capacity(items.len());
    for item in items {
        let Value::String(name) = item else {
            return Err(unread(place, "a list of strings", Some(item)));
        };
        names.push(name);
    }
    Ok(names)
}

fn names_value<'a>(names: impl IntoIterator<Item = &'a Text>) -> Value {
    Value::Array(names.into_iter().cloned().map(Value::String).collect())
}

#[derive(Default)]
struct Ignores(Vec<(Text, Vec<Text>)>);

impl Ignores {
    fn of(&self, target: &Text) -> &[Text] {
        let found = self.0.iter().find(|(name, _)| name == target);
        found.map_or(&[], |(_, names)| names)
    }

    fn slot(&mut self, target: &Text) -> &mut Vec<Text> {
        let at = match self.0.iter().position(|(name, _)| name == target) {
            Some(at) => at,
            None => {
                self.0.push((target.clone(), Vec::new()));
                self.0.len() - 1
            }
        };
        &mut self.0[at].1
    }

    fn value(&self) -> Value {
        let mut out = Object::new();
        for (target, names) in &self.0 {
            out.insert(target.clone(), names_value(names));
        }
        Value::Object(out)
    }
}

fn cited(record: &Object) -> Vec<&Text> {
    let mut cited = Vec::new();
    if let Some(Value::Array(tests)) = record.get("tests") {
        cited.extend(tests.iter().filter_map(|test| match test {
            Value::String(test) => Some(test),
            _ => None,
        }));
    }
    if let Some(Value::Array(controls)) = record.get("controls") {
        cited.extend(controls.iter().filter_map(|control| match control {
            Value::Object(control) => match control.get("test") {
                Some(Value::String(test)) => Some(test),
                _ => None,
            },
            _ => None,
        }));
    }
    cited
}

/// `Catalog` holds the obligation catalog a declaration reads and the fuzz lanes
/// [`qualified_lanes`] reads from the inventory, the lanes whose records [`check_shape`] admits
/// with an empty `tests` list and an empty `controls` list.
#[derive(Clone, Copy)]
struct Catalog<'a> {
    document: &'a Value,
    fuzz: &'a [Text],
}

/// `Lanes` names the qualified lanes of an inventory, each list in the inventory's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lanes {
    /// The names of the lane maps that omit `target`.
    pub fuzz: Vec<Text>,
    /// The names of the lane maps that hold a `target`.
    pub tests: Vec<Text>,
}

/// Only map-valued entries of the `qualified` map of `inventory` declare lanes.
pub fn qualified_lanes(inventory: &Value) -> Lanes {
    let mut lanes = Lanes::default();
    let Value::Object(inventory) = inventory else {
        return lanes;
    };
    let Some(Value::Object(qualified)) = inventory.get("qualified") else {
        return lanes;
    };
    for (lane, declared) in qualified.iter() {
        if let Value::Object(declared) = declared {
            let list = match declared.get("target") {
                None => &mut lanes.fuzz,
                Some(_) => &mut lanes.tests,
            };
            list.push(lane.clone());
        }
    }
    lanes
}

/// `shaped` returns the records of `catalog`, each of which [`check_shape`] admits. [`unlisted`]
/// counts the keys of a `records` map or the code points of a `records` text; a positive count
/// makes `shaped` check one text as record 0.
///
/// # Errors
///
/// `shaped` returns [`Error::Fault`] when [`records_of`] rejects the catalog. For the first record
/// that [`check_shape`] fails it returns [`Error::Refused`] with [`TOOL_FAILURE`] and the reason
/// `malformed catalog record <index>`, then ` with id <id>` for a map that holds an `id`, as
/// [`python::repr`] writes it, then `: ` and the sentence of the failed rule. `<index>` counts the
/// records from 0.
fn shaped<'a>(catalog: Catalog<'a>) -> Result<&'a [Value], Error> {
    let records = records_of(catalog.document)?;
    let key = Value::String(Text::default());
    let keys = (unlisted(catalog.document) > 0).then_some(&key);
    for (index, record) in keys.into_iter().chain(records).enumerate() {
        let Some(problem) = check_shape(record, catalog.fuzz) else {
            continue;
        };
        let mut words = text!("malformed catalog record ", index);
        if let Value::Object(record) = record
            && let Some(id) = record.get("id")
        {
            words = text!(words, " with id ", python::repr(id));
        }
        return Err(refused(TOOL_FAILURE, text!(words, ": ", problem)));
    }
    Ok(records)
}

pub(super) fn check_catalog(inventory: &Value, catalog: &Value) -> Result<(), Error> {
    let fuzz = qualified_lanes(inventory).fuzz;
    let catalog = Catalog {
        document: catalog,
        fuzz: &fuzz,
    };
    shaped(catalog).map(|_| ())
}

/// Iterating a map yields its keys; iterating a string yields its characters. Both iterations yield
/// strings. Because records are maps, `records_of` returns an empty slice for either kind, and
/// [`shaped`] refuses the first key or character.
fn records_of(catalog: &Value) -> Result<&[Value], Error> {
    let Value::Object(catalog) = catalog else {
        return Err(unread("the catalog", "a map", Some(catalog)));
    };
    match catalog.get("records") {
        None | Some(Value::Object(_) | Value::String(_)) => Ok(&[]),
        Some(Value::Array(records)) => Ok(records),
        other => Err(unread("the catalog's records", "a list", other)),
    }
}

/// `Witnessed` tracks one `required` target's witnesses and tests, including tests added from the
/// catalog. The first `committed` of `tests` are the ones the committed inventory lists, and the
/// catalog added the rest.
struct Witnessed<'a> {
    target: &'a Text,
    witnesses: &'a Value,
    object: &'a Object,
    tests: Vec<Text>,
    committed: usize,
    derived: bool,
}

/// `Lister` is one `required` target of a crate with the tests the committed inventory lists for
/// it. To the derivation of the `workspace` holder of another crate, a test such a target lists
/// is that target's test; the derivation of a holder of another job reads no `Lister`.
struct Lister<'a> {
    krate: &'a Text,
    target: &'a Text,
    witnesses: &'a Value,
    tests: HashSet<&'a Text>,
}

impl<'a> Lister<'a> {
    /// The architectures this target declares modules unbuilt for, and none for an `unbuilt`
    /// member that is no map.
    fn arches(&self) -> impl Iterator<Item = &'a Text> {
        let unbuilt = match self.witnesses {
            Value::Object(witnesses) => witnesses.get("unbuilt"),
            _ => None,
        };
        let arches = match unbuilt {
            Some(Value::Object(unbuilt)) => Some(unbuilt.iter().map(|(arch, _)| arch)),
            _ => None,
        };
        arches.into_iter().flatten()
    }

    /// Whether a build for `arch` compiles `test`, by this target's own `unbuilt` list. The
    /// target's ignores take no part: the derivation of its own crate refuses a test that the
    /// target requires and ignores. An ignore of the test by a target of another crate leaves
    /// the declaration standing, and the admission refuses a citation of a test any crate
    /// ignores.
    fn builds(&self, test: &Text, arch: &str) -> Result<bool, Error> {
        let prefixes = unbuilt(self.witnesses, Some(arch))?;
        Ok(!prefixes.iter().any(|prefix| test.starts_with(prefix)))
    }
}

/// `listers` returns each `required` target of `crates` whose witnesses hold `tests` as a list,
/// with the strings of that list. A crate's own derivation reports a target of another shape.
fn listers<'a>(crates: &[Crate<'a>]) -> Vec<Lister<'a>> {
    let mut listers = Vec::new();
    for held in crates {
        let Some(Value::Object(required)) = held.object.get("required") else {
            continue;
        };
        for (target, witnesses) in required.iter() {
            let Value::Object(object) = witnesses else {
                continue;
            };
            let Some(Value::Array(tests)) = object.get("tests") else {
                continue;
            };
            let tests = tests.iter().filter_map(|test| match test {
                Value::String(test) => Some(test),
                _ => None,
            });
            listers.push(Lister {
                krate: held.name,
                target,
                witnesses,
                tests: tests.collect(),
            });
        }
    }
    listers
}

/// `abroad` returns each test of `named`, the tests a job's records cite, that one target of
/// `outside` and no second required target lists, with that target. `local` names the target of the
/// job's own crate whose committed list holds a test.
///
/// # Errors
///
/// `abroad` returns [`Error::Refused`] with [`INVENTORY_MISMATCH`] for the first test of `named` that
/// a target of `outside` lists beside a second target of `outside` or a target `local` names: such a
/// test belongs to no one target.
fn abroad<'t, 'l>(
    job: &Text,
    named: &[&'t Text],
    outside: &[&'l Lister<'l>],
    local: impl Fn(&Text) -> Option<Text>,
) -> Result<HashMap<&'t Text, &'l Lister<'l>>, Error> {
    let shown = |lister: &Lister| text!(lister.target, " of crate ", lister.krate);
    let mut abroad = HashMap::new();
    for &test in named {
        let mut by = outside.iter().filter(|lister| lister.tests.contains(test));
        let Some(&first) = by.next() else {
            continue;
        };
        let second = by.next().map(|second| shown(second));
        let Some(second) = second.or_else(|| local(test)) else {
            abroad.insert(test, first);
            continue;
        };
        let targets = text!(shown(first), " and ", second);
        let words = text!("the required targets ", targets, " both list ", test);
        let cited = text!(", which a catalog ", job, " record cites");
        return Err(refused(INVENTORY_MISMATCH, text!(words, cited)));
    }
    Ok(abroad)
}

/// `twice` refuses an inventory in which two targets of `outside`, the required targets of the
/// crates other than the holder's, both list one test, whether or not a record cites it: such a
/// test could be placed in neither.
///
/// # Errors
///
/// `twice` returns [`Error::Refused`] with [`INVENTORY_MISMATCH`] for the least such test by the
/// order of its text, with the two targets that list it in the order of `outside`.
fn twice(outside: &[&Lister]) -> Result<(), Error> {
    let mut listed: HashMap<&Text, &Lister> = HashMap::new();
    let mut first: Option<(&Text, &Lister, &Lister)> = None;
    for &lister in outside {
        for &test in &lister.tests {
            let Some(&earlier) = listed.get(test) else {
                listed.insert(test, lister);
                continue;
            };
            if first.is_none_or(|(least, ..)| test < least) {
                first = Some((test, earlier, lister));
            }
        }
    }
    let Some((test, earlier, later)) = first else {
        return Ok(());
    };
    let shown = |lister: &Lister| text!(lister.target, " of crate ", lister.krate);
    let targets = text!(shown(earlier), " and ", shown(later));
    let words = text!("the required targets ", targets, " both list ", test);
    Err(refused(INVENTORY_MISMATCH, words))
}

/// `derived` returns the tests that catalog records contribute to `held[at]` for its job, or `None`
/// when its `catalog` field is missing or falsy. A truthy non-string job value causes an error. For
/// the job [`WORKSPACE`], a
/// cited test that a target of `outside`, the required targets of the other crates, lists is that
/// target's test: `derived` leaves it out, and it is runnable on an architecture unless that
/// target's own `unbuilt` list holds its module. Every other cited test, and each cited test of
/// another job, is runnable on an
/// architecture unless `ignored.of(held[at].target)` includes the test or its module is unbuilt
/// there. For the module check, `derived` uses another target in `held` that lists the test, or falls
/// back to `held[at]`.
///
/// # Errors
///
/// `derived` returns [`Error::Refused`] with [`INVENTORY_MISMATCH`] for a test the target lists that
/// the job's records cite, for the job [`WORKSPACE`] for the first cited test that a target of
/// `outside` and a second required target both list and then for the refusal of [`twice`],
/// and for an architecture on which a job record that cites a test has no runnable
/// test: an architecture listed in the `unbuilt` map of a target of `held` or, for the job
/// [`WORKSPACE`], of a target of `outside` that lists a cited test. The refusal names each crate that declares modules unbuilt
/// for that architecture, the scope first. For a target that names a job, `derived` returns the errors of [`shaped`] for the catalog
/// ahead of those: a fault for a catalog [`records_of`] rejects and a refusal with [`TOOL_FAILURE`]
/// for a record [`check_shape`] fails. For the job [`WORKSPACE`] and a target of `outside` that lists a
/// cited test, `derived` returns the fault of [`unbuilt`]: for a list of that target's `unbuilt`
/// map that is no list of strings, on the architecture of its own key, which the map brings in
/// whatever the list holds; and for an `unbuilt` member that is no map, which names no
/// architecture of its own, on an architecture that a target of `held` or another such target
/// declares.
fn derived(
    scope: &Text,
    held: &[Witnessed],
    at: usize,
    ignored: &Ignores,
    catalog: Catalog,
    outside: &[&Lister],
) -> Result<Option<Vec<Text>>, Error> {
    let own = &held[at];
    let job = match own.object.get("catalog") {
        Some(Value::String(job)) if !job.is_empty() => job,
        Some(other) if python::truthy(other) => {
            let place = text!("the catalog job of ", own.target, " in ", scope);
            return Err(unread(place, "a string", Some(other)));
        }
        _ => return Ok(None),
    };
    let mut records = Vec::new();
    for record in shaped(catalog)? {
        if let Value::Object(record) = record
            && matches!(record.get("job"), Some(Value::String(found)) if found == job)
        {
            records.push((record, cited(record)));
        }
    }
    let mut seen = HashSet::new();
    let cited = records.iter().flat_map(|(_, tests)| tests.iter().copied());
    let named: Vec<&Text> = cited.filter(|test| seen.insert(*test)).collect();
    let repeated: BTreeSet<&Text> = own
        .tests
        .iter()
        .filter(|test| seen.contains(test))
        .collect();
    if !repeated.is_empty() {
        let words = text!(scope, " repeats catalog ", job, " tests in ", own.target);
        return Err(refused(
            INVENTORY_MISMATCH,
            text!(words, ": ", listed(repeated)),
        ));
    }
    let mut others: HashMap<&Text, usize> = HashMap::new();
    // A second listing is a committed one: a test an earlier holder of the crate gained from
    // the catalog is no list of the inventory, so the order of the targets decides nothing here.
    let mut committed: HashMap<&Text, usize> = HashMap::new();
    for (other, witnessed) in held.iter().enumerate().filter(|(other, _)| *other != at) {
        others.extend(witnessed.tests.iter().map(|name| (name, other)));
        let listed = &witnessed.tests[..witnessed.committed];
        committed.extend(listed.iter().map(|name| (name, other)));
    }
    let local = |test: &Text| {
        let other = committed.get(test)?;
        Some(text!(held[*other].target, " of ", scope))
    };
    let abroad = if *job == WORKSPACE {
        let abroad = abroad(job, &named, outside, local)?;
        twice(outside)?;
        abroad
    } else {
        HashMap::new()
    };
    let ignores: HashSet<&Text> = ignored.of(own.target).iter().collect();
    // Each architecture with the crates that declare modules unbuilt for it: the scope where one
    // of its targets does, then the crate of each cited test whose own target does.
    let mut arches: BTreeMap<&Text, Vec<Text>> = BTreeMap::new();
    for witnessed in held {
        match witnessed.object.get("unbuilt") {
            None => {}
            Some(Value::Object(unbuilt)) => {
                for (arch, _) in unbuilt.iter() {
                    arches.entry(arch).or_insert_with(|| vec![scope.clone()]);
                }
            }
            other => {
                let place = text!("the unbuilt modules of ", witnessed.target, " in ", scope);
                return Err(unread(place, "a map", other));
            }
        }
    }
    for lister in named.iter().filter_map(|test| abroad.get(test)) {
        let declarer = text!("crate ", lister.krate);
        for arch in lister.arches() {
            let declarers = arches.entry(arch).or_default();
            if !declarers.contains(&declarer) {
                declarers.push(declarer.clone());
            }
        }
    }
    for (arch, declarers) in arches {
        let mut declarer = text!(declarers[0], " declares");
        for other in &declarers[1..] {
            declarer = text!(declarer, " and ", other, " declares");
        }
        let Some(name) = arch.to_str() else {
            let words = text!(declarer, " unbuilt modules for ", arch);
            return Err(Error::Fault(text!(words, ", which holds a lone surrogate")));
        };
        let prefixes = held
            .iter()
            .map(|witnessed| unbuilt(witnessed.witnesses, Some(name)))
            .collect::<Result<Vec<_>, _>>()?;
        let mut runnable: HashSet<&Text> = HashSet::new();
        for &test in &named {
            let runs = match abroad.get(test) {
                Some(lister) => lister.builds(test, name)?,
                None => {
                    let holder = others.get(test).copied().unwrap_or(at);
                    let built = !prefixes[holder]
                        .iter()
                        .any(|prefix| test.starts_with(prefix));
                    built && !ignores.contains(test)
                }
            };
            if runs {
                runnable.insert(test);
            }
        }
        let mut bare: Vec<Text> = records
            .iter()
            .filter(|(_, tests)| {
                !tests.is_empty() && !tests.iter().any(|test| runnable.contains(test))
            })
            .map(|(record, _)| {
                record
                    .get("id")
                    .map_or_else(|| Text::from("None"), python::str_of)
            })
            .collect();
        if !bare.is_empty() {
            bare.sort_unstable();
            let words = text!(
                declarer,
                " unbuilt for ",
                arch,
                " every runnable test of the"
            );
            let records = text!(
                " catalog ",
                job,
                " records ",
                listed(&bare),
                " in ",
                own.target
            );
            return Err(refused(INVENTORY_MISMATCH, text!(words, records)));
        }
    }
    let added = |name: &&Text| {
        !others.contains_key(name) && !ignores.contains(name) && !abroad.contains_key(name)
    };
    Ok(Some(named.into_iter().filter(added).cloned().collect()))
}

/// `derive_witnesses` returns `required` with the tests of [`derived`] behind those of each target
/// that names a catalog job. `outside` holds the required targets of the other crates for a crate's
/// map, and nothing for the `asan` entry, whose targets take no part in that rule.
fn derive_witnesses(
    scope: &Text,
    required: &Object,
    ignored: &Ignores,
    catalog: Catalog,
    outside: &[&Lister],
) -> Result<Object, Error> {
    let mut held = Vec::with_capacity(required.len());
    for (target, witnesses) in required.iter() {
        let object = map(
            Some(witnesses),
            text!("the witnesses of ", target, " in ", scope),
        )?;
        let place = text!("the tests of ", target, " in ", scope);
        let tests = strings(object.get("tests"), place)?;
        let tests: Vec<Text> = tests.into_iter().cloned().collect();
        held.push(Witnessed {
            target,
            witnesses,
            object,
            committed: tests.len(),
            tests,
            derived: false,
        });
    }
    for witnessed in &held {
        let ignores = ignored.of(witnessed.target);
        let controls: BTreeSet<&Text> = witnessed
            .tests
            .iter()
            .filter(|test| ignores.contains(test))
            .collect();
        if !controls.is_empty() {
            let words = text!(scope, " requires controls it ignores in ", witnessed.target);
            return Err(refused(
                INVENTORY_MISMATCH,
                text!(words, ": ", listed(controls)),
            ));
        }
    }
    for at in 0..held.len() {
        if let Some(added) = derived(scope, &held, at, ignored, catalog, outside)? {
            held[at].tests.extend(added);
            held[at].derived = true;
        }
    }
    let mut out = required.clone();
    for witnessed in held.iter().filter(|witnessed| witnessed.derived) {
        let mut witnesses = witnessed.object.clone();
        witnesses.insert("tests", names_value(&witnessed.tests));
        out.insert(witnessed.target.clone(), Value::Object(witnesses));
    }
    Ok(out)
}

struct Module<'a> {
    name: &'a Text,
    object: &'a Object,
    tests: Vec<&'a Text>,
    ignored: Vec<Text>,
}

struct Crate<'a> {
    name: &'a Text,
    object: &'a Object,
    ignored: Ignores,
}

fn crate_of<'a, 'b>(crates: &'b [Crate<'a>], name: &Text) -> Result<&'b Crate<'a>, Error> {
    crates.iter().find(|held| held.name == name).ok_or_else(|| {
        let words = text!("crate ", name, " is absent where a declaration reads");
        Error::Fault(text!(words, " its ignores"))
    })
}

/// `cited_tests` returns the test names that a catalog record cites: the strings of its `tests` list,
/// then the string `test` of each map of its `controls` list. A `tests` or `controls` member of
/// another type contributes zero names. `cited_tests` returns an empty vector for a non-map `record`.
pub fn cited_tests(record: &Value) -> Vec<Text> {
    match record {
        Value::Object(record) => cited(record).into_iter().cloned().collect(),
        _ => Vec::new(),
    }
}

/// `declare` returns `inventory`, a document that [`check_inventory`] passes, with the ignores of
/// `registry` and the controls of `catalog`. Each row of `registry` adds its id to the `ignored` list
/// of the Loom module, the `miri` cfg, the crate's target or the `asan` target that its cfg and target
/// name; a crate's and the `asan` entry's `ignored` map hold each target from its first row on, and an
/// `asan` target holds its crate's ignores ahead of its own. `derive_witnesses` then extends the
/// required targets of each crate and of the `asan` entry.
///
/// # Errors
///
/// `declare` returns [`Error::Refused`] with [`INVENTORY_MISMATCH`] at the first of these, in this
/// order: a row whose cfg and target the inventory does not declare; a Loom module that ignores a
/// test outside its `tests`; a test of the `miri` cfg or of the `miri_sweep` entry among the `miri`
/// ignores; for each crate, a required control among its target's ignores and then the refusals of
/// [`derived`]; an `asan` row that repeats an ordinary ignore of its target; the same two refusals for
/// the `asan` entry; a test of the `qemu` entry outside its target's ignores; and a test of a
/// qualified test lane whose `ignored` flag differs from the test's membership in its target's
/// ignores. Where a required target names a job, `declare` returns [`Error::Refused`] with
/// [`TOOL_FAILURE`] for the first record of `catalog` that [`check_shape`] fails under the fuzz
/// lanes [`qualified_lanes`] reads from `inventory`, and for the first key of a `records` map or
/// character of a `records` string, in the place of the refusals of [`derived`] for that target.
/// `declare` returns [`Error::Fault`] when [`records_of`] rejects the catalog and when a member of
/// `inventory` has another type than the schema gives it.
pub fn declare(inventory: &Value, registry: &Registry, catalog: &Value) -> Result<Value, Error> {
    let top = map(Some(inventory), "the inventory")?;
    let fuzz = qualified_lanes(inventory).fuzz;
    let catalog = Catalog {
        document: catalog,
        fuzz: &fuzz,
    };
    let loom = map(top.get("loom"), "the loom cfg")?;
    let miri = map(top.get("miri"), "the miri cfg")?;
    let ordinary = map(top.get("ordinary"), "the ordinary cfg")?;
    let asan = map(top.get(ASAN), "the asan entry")?;
    let sweep = map(top.get("miri_sweep"), "the miri_sweep entry")?;
    let mut modules = Vec::with_capacity(loom.len());
    for (name, declaration) in loom.iter() {
        let object = map(Some(declaration), text!("loom module ", name))?;
        let tests = strings(
            object.get("tests"),
            text!("the tests of loom module ", name),
        )?;
        modules.push(Module {
            name,
            object,
            tests,
            ignored: Vec::new(),
        });
    }
    let miri_target = string(miri.get("target"), "the miri cfg's target")?;
    let miri_tests = strings(miri.get("tests"), "the miri cfg's tests")?;
    let sweep_tests = strings(sweep.get("tests"), "the miri_sweep entry's tests")?;
    let mut miri_ignored = Vec::new();
    let (mut crates, mut owners) = (Vec::with_capacity(ordinary.len()), HashMap::new());
    for (name, declaration) in ordinary.iter() {
        let object = map(Some(declaration), text!("crate ", name))?;
        for target in strings(object.get("targets"), text!("the targets of crate ", name))? {
            owners.insert(target, crates.len());
        }
        crates.push(Crate {
            name,
            object,
            ignored: Ignores::default(),
        });
    }
    let asan_targets = strings(asan.get("targets"), "the asan entry's targets")?;
    let mut sanitized = Ignores::default();
    for row in registry.rows() {
        let Key { cfg, target, id } = row.key();
        let list = if *cfg == "loom" {
            let module = modules.iter_mut().find(|module| module.name == target);
            module.map(|module| &mut module.ignored)
        } else if *cfg == "miri" {
            (target == miri_target).then_some(&mut miri_ignored)
        } else if *cfg == "ordinary" {
            let owner = owners.get(target).map(|&at| &mut crates[at]);
            owner.map(|owner| owner.ignored.slot(target))
        } else if *cfg == ASAN && asan_targets.contains(&target) {
            Some(sanitized.slot(target))
        } else {
            None
        };
        let Some(list) = list else {
            let words = text!("registry row ", id, " names ", cfg, " target ", target);
            let undeclared = ", which the inventory does not declare";
            return Err(refused(INVENTORY_MISMATCH, text!(words, undeclared)));
        };
        list.push(id.clone());
    }
    for module in &modules {
        if module
            .ignored
            .iter()
            .any(|name| !module.tests.contains(&name))
        {
            let words = text!(
                "loom module ",
                module.name,
                " ignores tests it does not declare"
            );
            return Err(refused(INVENTORY_MISMATCH, words));
        }
    }
    for (scope, tests) in [("miri cfg", &miri_tests), ("miri sweep", &sweep_tests)] {
        let ignored: BTreeSet<&Text> = tests
            .iter()
            .copied()
            .filter(|test| miri_ignored.contains(test))
            .collect();
        if !ignored.is_empty() {
            let words = text!("the ", scope, " selects tests the interpreter ignores: ");
            return Err(refused(INVENTORY_MISMATCH, text!(words, listed(ignored))));
        }
    }
    let mut declared = top.clone();
    let mut copied = loom.clone();
    for module in &modules {
        let mut declaration = module.object.clone();
        declaration.insert("ignored", names_value(&module.ignored));
        copied.insert(module.name.clone(), Value::Object(declaration));
    }
    declared.insert("loom", Value::Object(copied));
    let mut copied = miri.clone();
    copied.insert("ignored", names_value(&miri_ignored));
    declared.insert("miri", Value::Object(copied));
    let mut copied = ordinary.clone();
    let listers = listers(&crates);
    for held in &crates {
        let scope = text!("crate ", held.name);
        let mut declaration = held.object.clone();
        declaration.insert("ignored", held.ignored.value());
        if let Some(required) = held.object.get("required") {
            let required = map(Some(required), text!("the required map of ", scope))?;
            let outside: Vec<&Lister> = listers
                .iter()
                .filter(|lister| lister.krate != held.name)
                .collect();
            let required = derive_witnesses(&scope, required, &held.ignored, catalog, &outside)?;
            declaration.insert("required", Value::Object(required));
        }
        copied.insert(held.name.clone(), Value::Object(declaration));
    }
    declared.insert("ordinary", Value::Object(copied));
    let asan = (asan, asan_targets.as_slice(), &sanitized);
    sanitized_and_lanes(declared, top, asan, &crates, &owners, catalog)
}

fn sanitized_and_lanes(
    mut declared: Object,
    top: &Object,
    (asan, asan_targets, sanitized): (&Object, &[&Text], &Ignores),
    crates: &[Crate],
    owners: &HashMap<&Text, usize>,
    catalog: Catalog,
) -> Result<Value, Error> {
    let mut asan_ignored = Ignores::default();
    for target in asan_targets {
        let Some(owner) = owners.get(target) else {
            let words = text!(
                "asan target ",
                target,
                " is absent from the crates' targets"
            );
            return Err(Error::Fault(text!(
                words,
                " where a declaration reads its ignores"
            )));
        };
        let ordinary = crates[*owner].ignored.of(target);
        let extra = sanitized.of(target);
        let repeated: BTreeSet<&Text> = extra
            .iter()
            .filter(|name| ordinary.contains(name))
            .collect();
        if !repeated.is_empty() {
            let words = text!("the asan registry rows repeat ordinary ignores of ", target);
            return Err(refused(
                INVENTORY_MISMATCH,
                text!(words, ": ", listed(repeated)),
            ));
        }
        let slot = asan_ignored.slot(target);
        slot.clear();
        slot.extend(ordinary.iter().chain(extra).cloned());
    }
    let scope = Text::from("the asan entry");
    let required = map(asan.get("required"), "the asan entry's required map")?;
    let required = derive_witnesses(&scope, required, &asan_ignored, catalog, &[])?;
    let mut copied = asan.clone();
    copied.insert("ignored", asan_ignored.value());
    copied.insert("required", Value::Object(required));
    declared.insert(ASAN, Value::Object(copied));
    for (_, entry) in SCOPED {
        let place = text!("the ", entry, " entry");
        let scoped = map(top.get(entry), &place)?;
        let tests = strings(scoped.get("tests"), text!(place, "'s tests"))?;
        let owner = string(scoped.get("crate"), text!(place, "'s crate"))?;
        let target = string(scoped.get("target"), text!(place, "'s target"))?;
        let ignores = crate_of(crates, owner)?.ignored.of(target);
        let unignored: BTreeSet<&Text> = tests
            .iter()
            .copied()
            .filter(|test| !ignores.contains(test))
            .collect();
        if !unignored.is_empty() {
            let words = text!(place, " selects tests its target does not ignore: ");
            return Err(refused(INVENTORY_MISMATCH, text!(words, listed(unignored))));
        }
    }
    for (lane, declaration) in map(top.get("qualified"), "the qualified entry")?.iter() {
        let place = text!("qualified lane ", lane);
        let object = map(Some(declaration), &place)?;
        let Some(target) = object.get("target") else {
            continue;
        };
        let selection: BTreeSet<Text> = selection_of(declaration)?.into_iter().collect();
        let owner = string(object.get("crate"), text!("the crate of ", place))?;
        let target = string(Some(target), text!("the target of ", place))?;
        let ignores: HashSet<&Text> = crate_of(crates, owner)?.ignored.of(target).iter().collect();
        let Some(among) = object.get("ignored").map(python::truthy) else {
            return Err(unread(
                text!("the ignored flag of ", place),
                "a boolean",
                None,
            ));
        };
        let wrong: Vec<&Text> = selection
            .iter()
            .filter(|name| ignores.contains(name) != among)
            .collect();
        if !wrong.is_empty() {
            let words = text!(
                place,
                " selects tests on the wrong side of its target's ignores: "
            );
            return Err(refused(INVENTORY_MISMATCH, text!(words, listed(wrong))));
        }
    }
    Ok(Value::Object(declared))
}

/// `parsed` reads the file at `path` through `reader` and parses it as the JSON document `kind` names
/// in a reason.
///
/// # Errors
///
/// `parsed` propagates refusals and faults from `reader`. It returns [`Error::Refused`] with
/// [`TOOL_FAILURE`], `unreadable <kind> <path>: ` and the words of [`json::Error`], for a text that
/// is no JSON and nests at most [`json::MAX_DEPTH`] levels. It returns [`Error::Fault`] for a text
/// whose parse the allocator refuses, when the parser reports [`json::DEPTH_REASON`], or when parsing
/// succeeds and brackets outside strings nest past [`MAX_REGISTRY_DEPTH`] levels.
pub(super) fn parsed(
    path: &Path,
    kind: &str,
    reader: &dyn Fn(&Path) -> Result<Text, Error>,
) -> Result<Value, Error> {
    let text = reader(path)?;
    // `reader` decodes the file's bytes as UTF-8, so its text holds no lone surrogate.
    let content = text.to_str().expect("a text decoded from UTF-8");
    let fault = |words: Text| Error::Fault(text!("the ", kind, " ", path, words));
    let deep = || fault(text!(" nests past ", MAX_REGISTRY_DEPTH, " levels"));
    let document = json::try_parse(content)
        .map_err(|unfit| fault(text!(" is refused by the allocator: ", unfit.to_string())))?
        .map_err(|error| {
            if error.reason() == json::DEPTH_REASON {
                deep()
            } else {
                let words = text!("unreadable ", kind, " ", path, ": ", error.to_string());
                refused(TOOL_FAILURE, words)
            }
        })?;
    if depth(content) > MAX_REGISTRY_DEPTH {
        return Err(deep());
    }
    Ok(document)
}

/// `load_inventory` returns the declared inventory of the three files: it parses the file at
/// `inventory`, checks it with [`check_inventory`], loads the file at `registry` under the inventory's
/// baseline with [`load_registry`], parses the file at `catalog` and returns what [`declare`] makes of
/// the three. It reads each file once, through [`read`], and trusts the directories that hold them.
///
/// # Errors
///
/// `load_inventory` returns the first error in the order of its steps: an error of [`parsed`] for the
/// inventory; [`Error::Refused`] with [`TOOL_FAILURE`], `malformed inventory <path>: ` and the problem
/// [`check_inventory`] gives, or its fault; an error of [`load_registry`]; an error of [`parsed`] for
/// the catalog; and an error of [`declare`].
pub fn load_inventory(inventory: &Path, registry: &Path, catalog: &Path) -> Result<Value, Error> {
    declared_with_registry(inventory, registry, catalog, &read).map(|loaded| loaded.declared)
}

/// `Committed` holds the three documents a load reads ahead of its declaration: the inventory, which
/// [`check_inventory`] passes, the registry loaded under the inventory's baseline, and the catalog as
/// its text parses.
pub struct Committed {
    pub inventory: Value,
    pub registry: Registry,
    pub catalog: Value,
}

/// `read_committed` takes `document`, its caller's parse of the inventory at `inventory`, reads the
/// registry and the catalog as [`load_inventory`] reads them and declares nothing. The inventory it
/// checks is the one it returns: it opens no file at `inventory`, which names the document in a
/// refusal. A
/// caller that judges the catalog's records itself gives [`declare`] the records it admits, so that
/// its own report names each record [`check_shape`] fails.
///
/// # Errors
///
/// `read_committed` returns the errors of [`load_inventory`] ahead of its declaration, but for those
/// of the inventory's read and parse.
pub fn read_committed(
    document: Value,
    inventory: &Path,
    registry: &Path,
    catalog: &Path,
) -> Result<Committed, Error> {
    committed_of(document, inventory, registry, catalog, &read)
}

pub(super) struct Documents {
    pub declared: Value,
    pub registry: Registry,
    pub committed: Value,
    pub catalog: Value,
}

pub(super) fn declared_with_registry(
    inventory: &Path,
    registry: &Path,
    catalog: &Path,
    reader: &dyn Fn(&Path) -> Result<Text, Error>,
) -> Result<Documents, Error> {
    let document = parsed(inventory, "inventory", reader)?;
    let read = committed_of(document, inventory, registry, catalog, reader)?;
    Ok(Documents {
        declared: declare(&read.inventory, &read.registry, &read.catalog)?,
        registry: read.registry,
        committed: read.inventory,
        catalog: read.catalog,
    })
}

fn committed_of(
    document: Value,
    inventory: &Path,
    registry: &Path,
    catalog: &Path,
    reader: &dyn Fn(&Path) -> Result<Text, Error>,
) -> Result<Committed, Error> {
    if let Some(problem) = check_inventory(&document)? {
        let words = text!("malformed inventory ", inventory, ": ", problem);
        return Err(refused(TOOL_FAILURE, words));
    }
    let baseline = match &document {
        Value::Object(top) => top.get("baseline"),
        _ => None,
    };
    let baseline = string(baseline, "the inventory's baseline")?;
    let Some(baseline) = baseline.to_str() else {
        return Err(unread("the inventory's baseline", "a revision", None));
    };
    let rows = registry_through(registry, baseline, reader)?;
    let records = parsed(catalog, "catalog", reader)?;
    Ok(Committed {
        inventory: document,
        registry: rows,
        catalog: records,
    })
}

#[cfg(test)]
#[path = "inventory_tests.rs"]
mod tests;
