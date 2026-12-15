//! The static contract of the TLC judge: the registry's sections agree with the runner's cases and with
//! the models and configurations under `tla/`, and each kill case has a passing baseline and an edit
//! that an action of `Next` reaches.
//!
//! [`static_contract`] applies its rules in one fixed order and returns the first breach as a tool
//! failure. The rules from the case names through the kill bases form one block: inside it an
//! [`Error::Value`] becomes the tool failure with the error's sentence, and an [`Error::Os`] the tool
//! failure `[Errno N] <text>: '<path>'`; [`Error::Type`], [`Error::Runtime`] and [`Error::Key`] pass on
//! unchanged. The `uncontrolled` and `type_kills` rules follow the block, and their errors pass on as
//! they arise.
//!
//! Diagnostics format lists with Python's `repr`. The judge compares registry values with derived lists
//! using [`python::equal`] and tests registry list membership using [`python::same`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::registry::{Kind, Model, check_entries, runner, section};
use crate::genmc::refusal::{Error, tool_failure, unordered};
use crate::json::{Object, Value};
use crate::python;
use crate::text::{self, Text};
use crate::tla_check::{self, Case, PROFILES};

/// The record a judgment keeps for each kill case; [`static_contract`] derives it from the committed
/// cases and models.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Basis {
    /// The name of the first case by name that passes as the kill case's baseline.
    pub baseline: String,
    /// The actions of `Next` that reach the definition the mutation edits, in lexical order.
    pub mutated: Vec<String>,
}

/// A kill case with the property its outcome names.
struct Kill<'c> {
    case: &'c Case,
    property: String,
}

/// The `Safety` conjuncts of each model that defines `Safety`, keyed by its file name.
type Conjuncts = BTreeMap<Text, Vec<String>>;

/// The conjuncts, the kill cases sorted by name, and each kill case's [`Basis`] keyed by its name.
type Derived<'c> = (Conjuncts, Vec<Kill<'c>>, BTreeMap<String, Basis>);

/// A profile's cases keyed by name, with each kill case's [`Basis`] keyed by its name.
type Selected = (BTreeMap<String, Case>, BTreeMap<String, Basis>);

/// `static_contract` checks `registry` against the runner's `cases`, `models`, and the configurations
/// under `source`, and returns each kill case's [`Basis`], keyed by case name. A kill case is a case
/// for which [`tla_check::killing`] returns a property.
///
/// `models` stands for the listing of `source`: its names ending `.cfg` identify the configurations
/// and its names ending `.tla` identify the modules. To read `Safety`, `static_contract` decodes each
/// module's bytes as strict UTF-8 and normalizes `\r\n` and `\r` to `\n`. It reads each case's base and
/// mutation target by path under `source`. The `cases` map rules apply only when `pinned` is true.
///
/// # Errors
///
/// The first breach, in this order, is a tool failure:
///
/// 1. a case name the runner repeats: `the runner names the cases <list> more than once`;
/// 2. a case whose tier no profile of [`PROFILES`] runs: `<case>: no profile runs the tier <repr>`;
/// 3. with `pinned`, the `cases` section as [`section`] refuses it, then `the registry's cases omit
///    <list> and add <list>`;
/// 4. `<file> is the base of no case` for the first configuration by name no case uses, then
///    `<case>: the source holds no <file>` for a missing base or a missing target of a mutation;
/// 5. with `pinned`, each refusal of [`check_entries`];
/// 6. the `models` section as [`section`] refuses it, then `the registry's models <repr> hold a value
///    that is no JSON list`;
/// 7. `<file>: <sentence>` for the first module by name whose bytes are no UTF-8 (`the bytes are not
///    UTF-8 from byte <offset>`) or whose `Safety` [`tla_check::safety`] refuses;
/// 8. `the registry's models for <file> omit the Safety conjuncts <list> and add <list>`, with ` in
///    another order` where the two lists hold the same items, then `the registry's models name <list>,
///    the models that define Safety are <list>`;
/// 9. `<case> has no passing baseline that checks <property> at its module, base, specification,
///    settings, symmetry, configuration and tier` for the first kill case by name without one;
/// 10. for the first kill case by name, a refusal of [`tla_check::kill_basis`], `<case>: the mutation
///     edits <definition>, which its killing property <property> references`, or `<case>: no action of
///     Next reaches <definition>, the definition the mutation edits`;
/// 11. the `uncontrolled` section as [`section`] refuses it, `the registry's uncontrolled list for
///     <file> is <value>; no mutation case kills <list>`, then `the registry's uncontrolled lists name
///     <list>, the models that define Safety are <list>`;
/// 12. the `type_kills` section as [`section`] refuses it, then `the registry's type_kills <repr>
///     differ from the mutation cases TypeOK kills, <list>`.
///
/// Incomparable items in a registry `models` list cause [`Error::Type`]. The runner's library errors
/// retain the classes assigned by the registry's mapping. In rules 1 to 10, an [`Error::Value`] or an
/// [`Error::Os`] becomes the tool failure with its sentence.
pub fn static_contract(
    registry: &Object,
    cases: &[Case],
    models: &[Model],
    source: &Path,
    pinned: bool,
) -> Result<BTreeMap<String, Basis>, Error> {
    let (conjuncts, kills, basis) =
        derived(registry, cases, models, source, pinned).map_err(as_drift)?;
    uncontrolled(registry, &conjuncts, &kills)?;
    type_kills(registry, cases)?;
    Ok(basis)
}

fn as_drift(error: Error) -> Error {
    match error {
        Error::Value(sentence) => tool_failure(sentence),
        Error::Os(error) => tool_failure(error.to_string()),
        other => other,
    }
}

/// `derived` applies rules 1 to 10 of [`static_contract`] and returns the `Safety` conjuncts of the
/// models, the kill cases sorted by name, and each kill case's [`Basis`]. `derived` finds every
/// baseline before it calls `mutated` for the first kill case.
fn derived<'c>(
    registry: &Object,
    cases: &'c [Case],
    models: &[Model],
    source: &Path,
    pinned: bool,
) -> Result<Derived<'c>, Error> {
    let names = named_once(cases)?;
    run_by_a_profile(cases)?;
    let declared = if pinned {
        Some(cases_map(registry, &names)?)
    } else {
        None
    };
    source_files(cases, models)?;
    if let Some(declared) = declared {
        check_entries(declared, cases, source)?;
    }
    let conjuncts = listed_models(registry, models)?;
    let kills = kills(cases)?;
    let baselines = kills
        .iter()
        .map(|kill| baseline(kill, cases, source, &conjuncts))
        .collect::<Result<Vec<_>, _>>()?;
    let mut basis = BTreeMap::new();
    for (kill, baseline) in kills.iter().zip(baselines) {
        let mutated = mutated(kill, source)?;
        basis.insert(kill.case.name.clone(), Basis { baseline, mutated });
    }
    Ok((conjuncts, kills, basis))
}

fn string(item: &str) -> Value {
    Value::String(Text::from(item))
}

fn listed(items: impl IntoIterator<Item = Text>) -> String {
    python::repr(&Value::Array(
        items.into_iter().map(Value::String).collect(),
    ))
}

fn object<'r>(registry: &'r Object, name: &str) -> Result<&'r Object, Error> {
    match section(registry, name, Kind::Object)? {
        Value::Object(found) => Ok(found),
        _ => unreachable!("section returns a value of the kind it is given"),
    }
}

/// `named_once` returns the set of case names, or an error listing each repeated case name.
fn named_once(cases: &[Case]) -> Result<BTreeSet<Text>, Error> {
    let mut names = BTreeSet::new();
    let mut repeated = BTreeSet::new();
    for case in cases {
        let name = Text::from(case.name.as_str());
        if !names.insert(name.clone()) {
            repeated.insert(name);
        }
    }
    if !repeated.is_empty() {
        return Err(tool_failure(format!(
            "the runner names the cases {} more than once",
            listed(repeated)
        )));
    }
    Ok(names)
}

fn run_by_a_profile(cases: &[Case]) -> Result<(), Error> {
    let run: BTreeSet<&str> = PROFILES
        .iter()
        .flat_map(|(_, tiers)| tiers.iter().copied())
        .collect();
    match cases.iter().find(|case| !run.contains(case.tier.as_str())) {
        Some(case) => Err(tool_failure(format!(
            "{}: no profile runs the tier {}",
            case.name,
            Text::from(case.tier.as_str()).repr()
        ))),
        None => Ok(()),
    }
}

/// `cases_map` returns the registry's `cases` section where its names are the runner's `names`.
fn cases_map<'r>(registry: &'r Object, names: &BTreeSet<Text>) -> Result<&'r Object, Error> {
    let declared = object(registry, "cases")?;
    let held: BTreeSet<&Text> = declared.iter().map(|(name, _)| name).collect();
    let omitted: Vec<Text> = names
        .iter()
        .filter(|name| !held.contains(name))
        .cloned()
        .collect();
    let added: Vec<Text> = held
        .iter()
        .filter(|name| !names.contains(**name))
        .map(|name| (*name).clone())
        .collect();
    if !omitted.is_empty() || !added.is_empty() {
        return Err(tool_failure(format!(
            "the registry's cases omit {} and add {}",
            listed(omitted),
            listed(added)
        )));
    }
    Ok(declared)
}

fn named(models: &[Model], suffix: &str) -> BTreeSet<Text> {
    let suffix = Text::from(suffix);
    models
        .iter()
        .filter(|model| model.name.ends_with(&suffix))
        .map(|model| model.name.clone())
        .collect()
}

/// `source_files` requires every configuration of `models` to be a case's base, every case's base to
/// be a configuration, and every mutation case's target to be a module.
fn source_files(cases: &[Case], models: &[Model]) -> Result<(), Error> {
    let configs = named(models, ".cfg");
    let modules = named(models, ".tla");
    let bases: BTreeSet<Text> = cases
        .iter()
        .map(|case| Text::from(case.base.as_str()))
        .collect();
    if let Some(unused) = configs.difference(&bases).next() {
        return Err(tool_failure(format!("{unused} is the base of no case")));
    }
    for case in cases {
        let missing = if !configs.contains(&Text::from(case.base.as_str())) {
            Some(&case.base)
        } else if case.mutation.is_some() && !modules.contains(&Text::from(case.target.as_str())) {
            Some(&case.target)
        } else {
            None
        };
        if let Some(file) = missing {
            return Err(tool_failure(format!(
                "{}: the source holds no {file}",
                case.name
            )));
        }
    }
    Ok(())
}

/// `conjuncts` reads `Safety` from each module of `models`, in the order of their names.
fn conjuncts(models: &[Model]) -> Result<Conjuncts, Error> {
    let mut modules: Vec<&Model> = models
        .iter()
        .filter(|model| model.name.ends_with(&Text::from(".tla")))
        .collect();
    modules.sort_by(|one, other| one.name.cmp(&other.name));
    let mut found = Conjuncts::new();
    for model in modules {
        let failed = |sentence: String| tool_failure(format!("{}: {sentence}", model.name));
        let decoded = std::str::from_utf8(&model.bytes).map_err(|error| {
            failed(format!(
                "the bytes are not UTF-8 from byte {}",
                error.valid_up_to()
            ))
        })?;
        let read = tla_check::safety(&text::newlines(decoded.to_owned()))
            .map_err(runner)
            .map_err(|error| match error {
                Error::Value(sentence) => failed(sentence),
                other => other,
            })?;
        if let Some(conjuncts) = read {
            found.insert(model.name.clone(), conjuncts);
        }
    }
    Ok(found)
}

/// `listed_models` checks the registry's `models` section against the `Safety` conjuncts of the
/// modules of `models`, model by model in the order of their names, and returns those conjuncts.
fn listed_models(registry: &Object, models: &[Model]) -> Result<Conjuncts, Error> {
    let listed_models = object(registry, "models")?;
    if !listed_models
        .iter()
        .all(|(_, value)| matches!(value, Value::Array(_)))
    {
        return Err(tool_failure(format!(
            "the registry's models {} hold a value that is no JSON list",
            python::repr(&Value::Object(listed_models.clone()))
        )));
    }
    let conjuncts = conjuncts(models)?;
    let empty = Value::Array(Vec::new());
    let names: BTreeSet<&Text> = conjuncts
        .keys()
        .chain(listed_models.iter().map(|(name, _)| name))
        .collect();
    for name in names {
        let held = listed_models.get_text(name).unwrap_or(&empty);
        let Value::Array(items) = held else {
            unreachable!("every value of the models section is a list")
        };
        let mut found: Vec<String> = conjuncts.get(name).cloned().unwrap_or_default();
        let in_order = python::sorted(items.iter().collect::<Vec<_>>())
            .map_err(|pair| unordered(&format!("the registry's models for {name}"), &pair))?;
        let found_values: Vec<Value> = found.iter().map(|item| string(item)).collect();
        found.sort();
        let reordered = in_order.len() == found.len()
            && in_order
                .iter()
                .zip(&found)
                .all(|(item, conjunct)| python::same(item, &string(conjunct)));
        if !python::equal(held, &Value::Array(found_values.clone())) {
            let omitted: Vec<Value> = found_values
                .iter()
                .filter(|conjunct| !items.iter().any(|item| python::same(item, conjunct)))
                .cloned()
                .collect();
            let added: Vec<Value> = items
                .iter()
                .filter(|item| {
                    !found_values
                        .iter()
                        .any(|conjunct| python::same(item, conjunct))
                })
                .cloned()
                .collect();
            return Err(tool_failure(format!(
                "the registry's models for {name} omit the Safety conjuncts {} and add {}{}",
                python::repr(&Value::Array(omitted)),
                python::repr(&Value::Array(added)),
                if reordered { " in another order" } else { "" }
            )));
        }
    }
    let held: BTreeSet<&Text> = listed_models.iter().map(|(name, _)| name).collect();
    let defined: BTreeSet<&Text> = conjuncts.keys().collect();
    if held != defined {
        return Err(tool_failure(format!(
            "the registry's models name {}, the models that define Safety are {}",
            listed(held.into_iter().cloned()),
            listed(defined.into_iter().cloned())
        )));
    }
    Ok(conjuncts)
}

/// `kills` reads the killing property of each case in the runner's order and returns the kill cases
/// sorted by name.
fn kills(cases: &[Case]) -> Result<Vec<Kill<'_>>, Error> {
    let mut kills = Vec::new();
    for case in cases {
        if let Some(property) = tla_check::killing(case).map_err(runner)? {
            kills.push(Kill { case, property });
        }
    }
    kills.sort_by(|one, other| one.case.name.cmp(&other.case.name));
    Ok(kills)
}

type Shape<'c> = (&'c str, &'c str, &'c str, BTreeMap<&'c str, &'c str>, bool);

/// `shape` holds a case's module, base, specification, settings and symmetry; the settings compare as
/// a map, in any order.
fn shape(case: &Case) -> Shape<'_> {
    let settings = case
        .settings
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    (
        &case.module,
        &case.base,
        &case.spec,
        settings,
        case.symmetry,
    )
}

fn runs_with(case: &Case, other: &Case) -> bool {
    PROFILES
        .iter()
        .filter(|(_, tiers)| tiers.contains(&case.tier.as_str()))
        .all(|(_, tiers)| tiers.contains(&other.tier.as_str()))
}

/// `baseline` returns the name of the alphabetically first unmutated case that completes, shares the
/// kill case's [`shape`], runs in every profile that runs the kill case, generates the same statements
/// apart from its invariant and property statements, and checks the killing property in the kill's
/// own kind: an invariant directly or as a `Safety` conjunct of the target, and an action property as
/// a property.
fn baseline(
    kill: &Kill<'_>,
    cases: &[Case],
    source: &Path,
    conjuncts: &Conjuncts,
) -> Result<String, Error> {
    let (case, property) = (kill.case, &kill.property);
    let statements = tla_check::configuration(case, source)
        .and_then(|config| tla_check::unchecked(&config))
        .map_err(runner)?;
    let wanted = shape(case);
    let invariant = case.expected == tla_check::violation(property);
    let in_safety = conjuncts
        .get(&Text::from(case.target.as_str()))
        .is_some_and(|names| names.contains(property));
    let mut ordered: Vec<&Case> = cases.iter().collect();
    ordered.sort_by(|one, other| one.name.cmp(&other.name));
    for other in ordered {
        if other.mutation.is_some()
            || !tla_check::completes(other).map_err(runner)?
            || !runs_with(case, other)
            || shape(other) != wanted
        {
            continue;
        }
        let generated = tla_check::configuration(other, source).map_err(runner)?;
        let names = tla_check::checked(&generated).map_err(runner)?;
        let checks = if invariant {
            names.invariants.contains(property)
                || (names.invariants.iter().any(|name| name == "Safety") && in_safety)
        } else {
            names.properties.contains(property)
        };
        if tla_check::unchecked(&generated).map_err(runner)? == statements && checks {
            return Ok(other.name.clone());
        }
    }
    Err(tool_failure(format!(
        "{} has no passing baseline that checks {property} at its module, base, specification, \
         settings, symmetry, configuration and tier",
        case.name
    )))
}

/// `names_of` returns the texts of the list `member` of a kill basis, which
/// [`tla_check::kill_basis`] writes as a list of texts.
fn names_of(found: &Object, member: &str) -> Vec<String> {
    match found.get(member) {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(name) => name.to_string(),
                _ => unreachable!("a kill basis lists texts"),
            })
            .collect(),
        _ => unreachable!("a kill basis holds the list {member}"),
    }
}

/// `mutated` returns the actions of `Next` that reach the definition the kill case's mutation edits,
/// and returns an error if the killing property references the edited definition or the action list
/// is empty.
fn mutated(kill: &Kill<'_>, source: &Path) -> Result<Vec<String>, Error> {
    let found = tla_check::kill_basis(kill.case, source).map_err(runner)?;
    let Some(Value::String(definition)) = found.get("definition") else {
        unreachable!("a kill basis names the edited definition")
    };
    let definition = definition.to_string();
    if names_of(&found, "references").contains(&definition) {
        return Err(tool_failure(format!(
            "{}: the mutation edits {definition}, which its killing property {} references",
            kill.case.name, kill.property
        )));
    }
    let actions = names_of(&found, "actions");
    if actions.is_empty() {
        return Err(tool_failure(format!(
            "{}: no action of Next reaches {definition}, the definition the mutation edits",
            kill.case.name
        )));
    }
    Ok(actions)
}

/// `uncontrolled` requires the registry's `uncontrolled` section to list, for each model that defines
/// `Safety`, the surviving conjuncts in `Safety`'s order. The section's keys must exactly match the
/// models that define `Safety`; a conjunct survives if every kill case targeting its model names a
/// different property.
fn uncontrolled(registry: &Object, conjuncts: &Conjuncts, kills: &[Kill<'_>]) -> Result<(), Error> {
    let declared = object(registry, "uncontrolled")?;
    for (name, names) in conjuncts {
        let killed: BTreeSet<&str> = kills
            .iter()
            .filter(|kill| kill.case.target.as_bytes() == name.as_bytes())
            .map(|kill| kill.property.as_str())
            .collect();
        let derived: Vec<Value> = names
            .iter()
            .filter(|conjunct| !killed.contains(conjunct.as_str()))
            .map(|conjunct| string(conjunct))
            .collect();
        let listed = declared.get_text(name).unwrap_or(&Value::Null);
        let derived = Value::Array(derived);
        if !python::equal(listed, &derived) {
            return Err(tool_failure(format!(
                "the registry's uncontrolled list for {name} is {}; no mutation case kills {}",
                python::str_of(listed),
                python::repr(&derived)
            )));
        }
    }
    let held: BTreeSet<&Text> = declared.iter().map(|(name, _)| name).collect();
    let defined: BTreeSet<&Text> = conjuncts.keys().collect();
    if held != defined {
        return Err(tool_failure(format!(
            "the registry's uncontrolled lists name {}, the models that define Safety are {}",
            listed(held.into_iter().cloned()),
            listed(defined.into_iter().cloned())
        )));
    }
    Ok(())
}

/// `type_kills` requires the registry's `type_kills` section to be the names, sorted, of the mutation
/// cases whose outcome is the violation of `TypeOK`.
fn type_kills(registry: &Object, cases: &[Case]) -> Result<(), Error> {
    let outcome = tla_check::violation("TypeOK");
    let mut typed: Vec<Text> = cases
        .iter()
        .filter(|case| case.mutation.is_some() && case.expected == outcome)
        .map(|case| Text::from(case.name.as_str()))
        .collect();
    typed.sort();
    let typed = Value::Array(typed.into_iter().map(Value::String).collect());
    let declared = section(registry, "type_kills", Kind::List)?;
    if !python::equal(declared, &typed) {
        return Err(tool_failure(format!(
            "the registry's type_kills {} differ from the mutation cases TypeOK kills, {}",
            python::repr(declared),
            python::repr(&typed)
        )));
    }
    Ok(())
}

/// `contract` applies [`static_contract`], then returns the runner's cases of the tiers [`PROFILES`]
/// gives `profile`, keyed by name, with the kill bases. The registry's `profiles` section holds a list
/// of names for each tier; a tier it lacks holds none.
///
/// # Errors
///
/// `contract` returns each error of [`static_contract`] first. Then a `profile` outside [`PROFILES`]
/// is [`Error::Key`] with the profile's `repr`. A missing or non-object `profiles` section, `the
/// registry's profiles for <profile> are no JSON lists` where a tier's value is no list, and `profile
/// <profile> declares <list> the runner lacks and omits <list>`, both lists sorted, are tool
/// failures. A list or an object among the declared names, and two declared names without an order,
/// are [`Error::Type`].
pub fn contract(
    registry: &Object,
    profile: &str,
    cases: &[Case],
    models: &[Model],
    source: &Path,
    pinned: bool,
) -> Result<Selected, Error> {
    let basis = static_contract(registry, cases, models, source, pinned)?;
    let tiers = PROFILES
        .iter()
        .find(|(name, _)| *name == profile)
        .map(|(_, tiers)| *tiers)
        .ok_or_else(|| Error::Key(Text::from(profile).repr()))?;
    let selected: BTreeMap<String, Case> = cases
        .iter()
        .filter(|case| tiers.contains(&case.tier.as_str()))
        .map(|case| (case.name.clone(), case.clone()))
        .collect();
    let profiles = object(registry, "profiles")?;
    let mut lists = Vec::new();
    for tier in tiers {
        match profiles.get(tier) {
            None => {}
            Some(Value::Array(names)) => lists.push(names),
            Some(_) => {
                return Err(tool_failure(format!(
                    "the registry's profiles for {profile} are no JSON lists"
                )));
            }
        }
    }
    let mut declared: Vec<&Value> = Vec::new();
    for name in lists.into_iter().flatten() {
        if matches!(name, Value::Array(_) | Value::Object(_)) {
            return Err(Error::Type(format!(
                "the profile name {} is unhashable",
                python::repr(name)
            )));
        }
        if !declared.iter().any(|kept| python::same(kept, name)) {
            declared.push(name);
        }
    }
    let lacking: Vec<&Value> = declared
        .iter()
        .copied()
        .filter(|name| match name {
            Value::String(name) => name
                .to_str()
                .is_none_or(|name| !selected.contains_key(name)),
            _ => true,
        })
        .collect();
    let omitted: Vec<Text> = selected
        .keys()
        .filter(|name| {
            !declared
                .iter()
                .any(|held| python::same(held, &string(name)))
        })
        .map(|name| Text::from(name.as_str()))
        .collect();
    if !lacking.is_empty() || !omitted.is_empty() {
        let lacking = python::sorted(lacking)
            .map_err(|pair| unordered(&format!("the names profile {profile} declares"), &pair))?;
        return Err(tool_failure(format!(
            "profile {profile} declares {} the runner lacks and omits {}",
            python::repr(&Value::Array(lacking.into_iter().cloned().collect())),
            listed(omitted)
        )));
    }
    Ok((selected, basis))
}

/// `profile_cases` selects the cases whose tier belongs to `profile`, keyed by name, through
/// [`contract`] with `pinned` set to `true`. The registry must declare exactly the selected case
/// names across the profile's tiers.
pub fn profile_cases(
    registry: &Object,
    profile: &str,
    cases: &[Case],
    models: &[Model],
    source: &Path,
) -> Result<BTreeMap<String, Case>, Error> {
    contract(registry, profile, cases, models, source, true).map(|(selected, _)| selected)
}

#[cfg(test)]
#[path = "contract_tests.rs"]
mod tests;
