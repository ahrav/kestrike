//! The listing judges hold a `--list` and an `--ignored` listing to a declared inventory, and the run
//! judges hold a run's summaries to the report and the identities that a listing judge returned.
//!
//! A declared inventory is the committed inventory with each cfg's ignores and each catalog target's
//! controls written into it. [`judge_loom`], [`judge_ordinary`], [`judge_asan`], [`judge_miri`],
//! [`judge_scoped`] and [`judge_qualified`] each take the two listings as [`super::parse_listing`] returns
//! them, each target once, and return the selection's report, an object of counts for each target or Loom
//! module, with the [`Identities`]: for each key of the report, the names a run executes and the names
//! it ignores. [`judge_run`] writes a run's counts into the report and holds the counts and the outcome
//! names to the listing's; [`check_scoped_filter`] holds the filtered count of a run of exact IDs;
//! [`join_shares`] gives a target's calls by share as the summary of one call of the whole target;
//! [`loom_summaries`] names a Loom run's one summary by its module; and [`judge_sweep`] judges a run under
//! many seeds, one block of lines for each seed.
//!
//! Each judge makes its checks in a fixed order and stops at the first that fails. Its refusal carries
//! the report as the judge had built it by then: the counts of each target judged so far, and for a run
//! the counts written before the check that failed. Sets and sorted lists order names by code point, a
//! count of names keeps each repeat, and a refusal writes a list of names as [`python::repr`] writes a
//! list of strings.
//!
//! A judge returns [`Error::Fault`] where it cannot read a value: an inventory member of another shape
//! than a declared inventory holds, such as a crate without its `ignored` map; a report whose counts are
//! no object, lack a count the judge reads or hold one that is no integer; a target of a report that
//! [`Identities`] do not name; a sum or a seed of more than [`MAX_INTEGER_DIGITS`] digits; and a Loom
//! module whose name holds a lone surrogate, since [`Identities`] and summaries name their keys in
//! strings of scalar values. [`judge_sweep`] compares the seeds a run names with the declared count one
//! by one, so a declared count of any size is an execution mismatch where the run names other seeds.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;
use sha2::{Digest, Sha256};

use super::lane::{selection_of, unbuilt};
use super::report::{Identities, Identity, Listing, Reported, ZERO_SELECTION, count, identity_of};
use super::summaries::{
    DEFAULT_TARGET, DOC_PREFIX, EXECUTION_MISMATCH, Error, INVENTORY_MISMATCH, Refusal, Section,
    Summary, TOOL_FAILURE, new_summary, parse_summaries, unnamed_start,
};
use crate::classes::compiled;
use crate::json::{Integer, MAX_INTEGER_DIGITS, Object, Value};
use crate::python::{self, DIGIT};
use crate::text::{Piece, Text, text};

/// The cfgs that select exact ignored IDs of one ordinary target, each with the inventory entry it
/// judges.
pub const SCOPED: [(&str, &str); 1] = [("qemu", "qemu")];

/// The interpreter's cfgs, each with the inventory entry that names its selection.
pub const MIRI_SELECTIONS: [(&str, &str); 2] = [("miri", "miri"), ("miri-sweep", "miri_sweep")];

/// The words of the interpreter's line for an operation it does not model.
const UNSUPPORTED: &str = "unsupported operation";

/// The line the interpreter prints before the run of one seed.
static TRYING_SEED: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\ATrying seed: ({d}+)\z", d = *DIGIT)));

/// The start of the line the interpreter prints for a seed whose run failed.
static FAILING_SEED: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"\AFAILING SEED: ({d}+)", d = *DIGIT)));

const INVENTORY: &str = "the inventory";

fn refused(code: i32, reason: Text) -> Reported {
    Reported::from(Error::Refused(Refusal::new(code, reason)))
}

/// `member` reads the member `key` of `value`, which a fault names as `of`.
fn member<'a>(value: &'a Value, key: &str, of: impl Piece) -> Result<&'a Value, Error> {
    match value {
        Value::Object(object) => object
            .get(key)
            .ok_or_else(|| Error::Fault(text!(of, " holds no ", key))),
        _ => Err(Error::Fault(text!(of, " is no object"))),
    }
}

fn object(value: &Value, of: impl Piece) -> Result<&Object, Error> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(Error::Fault(text!(of, " is no object"))),
    }
}

fn string(value: &Value, of: impl Piece) -> Result<&Text, Error> {
    match value {
        Value::String(text) => Ok(text),
        _ => Err(Error::Fault(text!(of, " is no string"))),
    }
}

/// `strings` reads a list of names, which a fault names as `of` in the plural.
fn strings(value: &Value, of: impl Piece) -> Result<Vec<&Text>, Error> {
    let Value::Array(items) = value else {
        return Err(Error::Fault(text!(of, " are no list of strings")));
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(name) => Ok(name),
            _ => Err(Error::Fault(text!(of, " are no list of strings"))),
        })
        .collect()
}

fn integer(value: &Value, of: impl Piece) -> Result<&Integer, Error> {
    match value {
        Value::Integer(integer) => Ok(integer),
        _ => Err(Error::Fault(text!(of, " is no integer"))),
    }
}

fn list<'a>(names: impl IntoIterator<Item = &'a Text>) -> String {
    python::repr(&Value::Array(
        names
            .into_iter()
            .map(|name| Value::String(name.clone()))
            .collect(),
    ))
}

pub(super) fn list_of<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    python::repr(&Value::Array(
        names
            .into_iter()
            .map(|name| Value::String(Text::from(name)))
            .collect(),
    ))
}

fn set<'a>(names: impl IntoIterator<Item = &'a Text>) -> BTreeSet<&'a Text> {
    names.into_iter().collect()
}

fn outside<'a>(left: &BTreeSet<&'a Text>, right: &BTreeSet<&Text>) -> Vec<&'a Text> {
    left.iter()
        .filter(|name| !right.contains(*name))
        .copied()
        .collect()
}

/// `difference` is the integer `left - right`.
fn difference(left: usize, right: usize) -> Value {
    let (negative, size) = if left < right {
        (true, right - left)
    } else {
        (false, left - right)
    };
    Value::Integer(
        Integer::from_digits(negative, &size.to_string())
            .expect("a usize has fewer digits than an integer holds"),
    )
}

fn negated(integer: &Integer) -> Integer {
    let written = integer.to_string();
    let (negative, digits) = match written.strip_prefix('-') {
        Some(digits) => (false, digits),
        None => (true, written.as_str()),
    };
    Integer::from_digits(negative, digits).expect("an integer's digits read back")
}

/// `owned` returns the names as strings for an [`Identity`].
fn owned<'a>(names: impl IntoIterator<Item = &'a Text>) -> Result<BTreeSet<String>, Error> {
    names.into_iter().map(key).collect()
}

/// `key` returns `name` as a key of [`Identities`] or of a run's summaries.
fn key(name: &Text) -> Result<String, Error> {
    name.to_str().map(str::to_owned).ok_or_else(|| {
        Error::Fault(text!(
            "the name ",
            name.repr(),
            " holds a lone surrogate, which no identity or summary names"
        ))
    })
}

/// `Targets` preserves the target order of the source [`Listing`].
struct Targets(Vec<(Text, Vec<Text>)>);

impl Targets {
    fn of(listing: &Listing) -> Self {
        Self(
            listing
                .iter()
                .map(|(target, names)| {
                    let names = names.iter().map(|name| Text::from(name.as_str()));
                    (Text::from(target.as_str()), names.collect())
                })
                .collect(),
        )
    }

    fn names(&self, target: &Text) -> Option<&[Text]> {
        self.0
            .iter()
            .find(|(name, _)| name == target)
            .map(|(_, names)| names.as_slice())
    }

    fn keys(&self) -> BTreeSet<&Text> {
        self.0.iter().map(|(target, _)| target).collect()
    }

    fn total(&self) -> usize {
        self.0.iter().map(|(_, names)| names.len()).sum()
    }
}

/// `check_ignores` first requires `listed_ignored` and `declared_ignored` to contain the same tests. It
/// then requires `names` to contain every listed ignore. Each refusal identifies the target by `scope`.
fn check_ignores(
    scope: &Text,
    names: &[Text],
    listed_ignored: &[Text],
    declared_ignored: &[&Text],
    report: &Object,
) -> Result<(), Reported> {
    let (listed, declared) = (set(listed_ignored), set(declared_ignored.iter().copied()));
    let mismatch = |words: &str, tests| {
        Reported::refused(INVENTORY_MISMATCH, text!(scope, words, tests), report)
    };
    let undeclared = outside(&listed, &declared);
    if !undeclared.is_empty() {
        return Err(mismatch(" ignores undeclared tests ", list(undeclared)));
    }
    let missing = outside(&declared, &listed);
    if !missing.is_empty() {
        let words = " declares ignores absent from the --ignored listing ";
        return Err(mismatch(words, list(missing)));
    }
    let absent = outside(&listed, &set(names));
    if !absent.is_empty() {
        let words = " ignores tests absent from the --list listing ";
        return Err(mismatch(words, list(absent)));
    }
    Ok(())
}

/// Cargo prints each target's header in both listings, so a target of `listing` that `ignored` lacks
/// shows a capture cut short.
fn check_ignored_capture(
    listing: &Targets,
    ignored: &Targets,
    report: &Object,
) -> Result<(), Reported> {
    let lacking = outside(&listing.keys(), &ignored.keys());
    if lacking.is_empty() {
        return Ok(());
    }
    let reason = text!("the --ignored listing lacks targets ", list(lacking));
    Err(Reported::refused(TOOL_FAILURE, reason, report))
}

/// The listings must name one target: `module`'s declared binary, which lists exactly the module's
/// declared tests and ignores exactly its declared ignores. The report holds, under the module's name,
/// `listed`, `declared`, `target`, `runnable` and `declared_ignored`.
///
/// # Errors
///
/// [`Error::Refused`], in this order: with [`TOOL_FAILURE`] and no report for a module the inventory
/// lacks; with [`INVENTORY_MISMATCH`] and no report for listings that name more than one target; with
/// [`ZERO_SELECTION`] when `--list` lists zero tests; with [`INVENTORY_MISMATCH`] for a target
/// other than the declared binary; with [`TOOL_FAILURE`] for an `--ignored` listing without the target;
/// and with [`INVENTORY_MISMATCH`] for a declared test the listing omits, a listed test the module does
/// not declare, and ignores that disagree with the declared ones. [`Error::Fault`] for an inventory
/// member the judge cannot read and for a module whose name holds a lone surrogate.
pub fn judge_loom(
    inventory: &Value,
    module: &Text,
    listing: &Listing,
    ignored: &Listing,
) -> Result<(Object, Identities), Reported> {
    let loom = member(inventory, "loom", INVENTORY)?;
    let declared = match object(loom, "the inventory's loom cfg")?.get_text(module) {
        None | Some(Value::Null) => {
            let reason = text!("module ", module.repr(), " is not in the inventory");
            return Err(refused(TOOL_FAILURE, reason));
        }
        Some(declared) => declared,
    };
    let of = text!("loom module ", module);
    let (listing, ignored) = (Targets::of(listing), Targets::of(ignored));
    let (listed, captured) = (listing.keys(), ignored.keys());
    let spanned: BTreeSet<&Text> = listed.union(&captured).copied().collect();
    if spanned.len() > 1 {
        let reason = text!("module ", module, " listing spans targets ", list(spanned));
        return Err(refused(INVENTORY_MISMATCH, reason));
    }
    let default = Text::from(DEFAULT_TARGET);
    let target = listing.0.first().map_or(&default, |(target, _)| target);
    let names = listing.names(target).unwrap_or_default();
    let tests = strings(member(declared, "tests", &of)?, text!("the tests of ", of))?;
    let mut counts = Object::new();
    counts.insert("listed", count(names.len()));
    counts.insert("declared", count(tests.len()));
    counts.insert("target", Value::String(target.clone()));
    let report = |counts: &Object| {
        let mut report = Object::new();
        report.insert(module.clone(), Value::Object(counts.clone()));
        report
    };
    let refuse =
        |code, reason, counts: &Object| Err(Reported::refused(code, reason, &report(counts)));
    if names.is_empty() {
        let reason = text!("module ", module, " listed no tests in --list");
        return refuse(ZERO_SELECTION, reason, &counts);
    }
    let binary = member(declared, "target", &of)?;
    if !matches!(binary, Value::String(name) if name == target) {
        let found = text!("module ", module, " listing names binary ", target);
        let reason = text!(found, ", declared ", python::str_of(binary));
        return refuse(INVENTORY_MISMATCH, reason, &counts);
    }
    check_ignored_capture(&listing, &ignored, &report(&counts))?;
    let listed_ignored = ignored
        .names(target)
        .expect("the capture check found the target in the --ignored listing");
    let (named, declared_tests) = (set(names), set(tests.iter().copied()));
    let missing = outside(&declared_tests, &named);
    if !missing.is_empty() {
        let reason = text!("module ", module, " omits declared tests ", list(missing));
        return refuse(INVENTORY_MISMATCH, reason, &counts);
    }
    let extra = outside(&named, &declared_tests);
    if !extra.is_empty() {
        let reason = text!("module ", module, " lists undeclared tests ", list(extra));
        return refuse(INVENTORY_MISMATCH, reason, &counts);
    }
    let ignores = strings(
        member(declared, "ignored", &of)?,
        text!("the ignores of ", of),
    )?;
    let scope = text!("module ", module);
    check_ignores(&scope, names, listed_ignored, &ignores, &report(&counts))?;
    counts.insert("runnable", difference(names.len(), ignores.len()));
    counts.insert("declared_ignored", count(ignores.len()));
    let ignores = set(ignores);
    let identity = Identity {
        runnable: owned(outside(&named, &ignores))?,
        ignored: owned(ignores)?,
    };
    Ok((report(&counts), vec![(key(module)?, identity)]))
}

/// A module named twice in `modules` keeps its first place in the returned object.
fn module_counts<'a>(
    names: impl Iterator<Item = &'a str> + Clone,
    modules: impl IntoIterator<Item = &'a Text>,
) -> Object {
    let mut counts = Object::new();
    for module in modules {
        let prefix = text!(module, "::");
        let under = names
            .clone()
            .filter(|name| name.as_bytes().starts_with(prefix.as_bytes()));
        counts.insert(module.clone(), count(under.count()));
    }
    counts
}

/// From a target's `required` entry, `Witnesses` records the names of the modules and control tests
/// that a build compiles.
struct Witnesses<'a> {
    modules: Vec<&'a Text>,
    tests: Vec<&'a Text>,
}

/// `check_witnesses` refuses a target whose `runnable` names hold no test of a required module or lack a
/// required control. It returns the target's `witnesses` member: the count of runnable tests under each
/// module and the sorted controls.
fn check_witnesses(
    target: &Text,
    runnable: &BTreeSet<String>,
    required: &Witnesses<'_>,
    report: &Object,
) -> Result<Object, Reported> {
    let names = runnable.iter().map(String::as_str);
    let modules = module_counts(names, required.modules.iter().copied());
    let mut absent: Vec<&Text> = modules
        .iter()
        .filter(|(_, found)| *found == count(0))
        .map(|(module, _)| module)
        .collect();
    absent.sort();
    if !absent.is_empty() {
        let words = " lists no runnable test of required modules ";
        let reason = text!(target, words, list(absent));
        return Err(Reported::refused(INVENTORY_MISMATCH, reason, report));
    }
    let held = |name: &&Text| name.to_str().is_some_and(|name| runnable.contains(name));
    let missing: Vec<&Text> = set(required.tests.iter().copied())
        .into_iter()
        .filter(|name| !held(name))
        .collect();
    if !missing.is_empty() {
        let reason = text!(target, " omits required controls ", list(missing));
        return Err(Reported::refused(INVENTORY_MISMATCH, reason, report));
    }
    let mut controls = required.tests.clone();
    controls.sort();
    let controls = controls.into_iter().cloned().map(Value::String).collect();
    let mut witnesses = Object::new();
    witnesses.insert("runnable_modules", Value::Object(modules));
    witnesses.insert("controls", Value::Array(controls));
    Ok(witnesses)
}

/// `check_one_target` refuses a test that two `unit_tests` targets of one crate list, unless each of
/// those targets also lists it in `ignored`.
fn check_one_target(
    ordinary: &Object,
    crates: &[Text],
    listing: &Targets,
    ignored: &Targets,
    report: &Object,
) -> Result<(), Reported> {
    for name in crates {
        let Some(Value::Object(declared)) = ordinary.get_text(name) else {
            continue;
        };
        let Some(units) = declared.get("unit_tests") else {
            continue;
        };
        let units = strings(units, text!("the unit_tests of crate ", name))?;
        let mut seen: BTreeMap<&Text, Vec<&Text>> = BTreeMap::new();
        for target in units {
            for test in listing.names(target).unwrap_or_default() {
                seen.entry(test).or_default().push(target);
            }
        }
        let idle = |test: &Text, by: &[&Text]| {
            by.iter().all(|target| {
                ignored
                    .names(target)
                    .is_some_and(|names| names.contains(test))
            })
        };
        let shared: Vec<_> = seen
            .iter()
            .filter(|(test, by)| by.len() > 1 && !idle(test, by))
            .collect();
        if let Some((test, by)) = shared.first() {
            let found = text!(shared.len(), " unit tests of ", name);
            let first = text!(test, " by ", list(by.iter().copied()));
            let words = " are listed by more than one target, ";
            let reason = text!(found, words, first, ": a unit test builds in one target");
            return Err(Reported::refused(INVENTORY_MISMATCH, reason, report));
        }
    }
    Ok(())
}

/// `built` filters the expected inventory for `arch`: it returns the `required` witnesses and the
/// `ignored` entries outside module prefixes declared `unbuilt` for `arch`. `built` returns
/// [`INVENTORY_MISMATCH`] if any test in `names` starts with an `unbuilt` prefix.
fn built<'a>(
    target: &Text,
    names: &[Text],
    required: &'a Value,
    ignored: &[&'a Text],
    arch: Option<&str>,
    report: &Object,
) -> Result<(Witnesses<'a>, Vec<&'a Text>), Reported> {
    let prefixes = unbuilt(required, arch)?;
    let under = |name: &Text| prefixes.iter().any(|prefix| name.starts_with(prefix));
    let mut listed: Vec<&Text> = names.iter().filter(|name| under(name)).collect();
    listed.sort();
    if !listed.is_empty() {
        let words = " lists tests of modules unbuilt for ";
        let reason = text!(target, words, arch.unwrap_or_default(), " ", list(listed));
        return Err(Reported::refused(INVENTORY_MISMATCH, reason, report));
    }
    let of = text!("the required entry of ", target);
    let modules = member(required, "modules", &of)?;
    let modules = strings(modules, text!("the required modules of ", target))?;
    let tests = member(required, "tests", &of)?;
    let tests = strings(tests, text!("the required tests of ", target))?;
    let witnesses = Witnesses {
        modules: modules
            .into_iter()
            .filter(|module| !under(&text!(module, "::")))
            .collect(),
        tests: tests.into_iter().filter(|name| !under(name)).collect(),
    };
    let ignored = ignored.iter().copied().filter(|name| !under(name));
    Ok((witnesses, ignored.collect()))
}

/// `judge_ordinary` judges the listings of the targets `crates` declare, or of `targets` among them where
/// `targets` is nonempty. Each target's ignores and required witnesses are those its crate declares;
/// `entry`, when given, adds its `ignored` map to the crates' and gives its `required` map in place of
/// theirs. `arch` names the architecture the listing was built for. The report holds `listed`,
/// `runnable` and `declared_ignored` for each listed target, and `witnesses` for each target with
/// required witnesses.
///
/// # Errors
///
/// [`Error::Refused`], in this order: with [`TOOL_FAILURE`] and no report for a crate the inventory
/// lacks and for `targets` the crates do not declare; with [`ZERO_SELECTION`] when `--list` lists zero
/// tests; with [`INVENTORY_MISMATCH`] for a declared target the listing lacks, a listed target outside
/// the declared ones and an `--ignored` target the listing lacks; with [`TOOL_FAILURE`] for a listed
/// target the `--ignored` listing lacks;
/// target by target in listing order, with [`INVENTORY_MISMATCH`] for a listed
/// test of a module unbuilt for `arch` and for ignores that disagree with the declared ones; with
/// [`ZERO_SELECTION`] when the listed tests are all ignored; and, target by target in sorted order,
/// with [`INVENTORY_MISMATCH`] for a required module without a runnable test and for a required control
/// that is not runnable. [`Error::Fault`] for an inventory member the judge cannot read.
pub fn judge_ordinary(
    inventory: &Value,
    crates: &[Text],
    targets: &[Text],
    listing: &Listing,
    ignored: &Listing,
    entry: Option<&Value>,
    arch: Option<&str>,
) -> Result<(Object, Identities), Reported> {
    let ordinary = member(inventory, "ordinary", INVENTORY)?;
    let ordinary = object(ordinary, "the inventory's ordinary cfg")?;
    let mut declared_targets = BTreeSet::new();
    let mut declared_ignored: BTreeMap<&Text, &Value> = BTreeMap::new();
    let mut required: BTreeMap<&Text, &Value> = BTreeMap::new();
    for name in crates {
        let Some(declared) = ordinary.get_text(name) else {
            let reason = text!("crate ", name.repr(), " is not in the inventory");
            return Err(refused(TOOL_FAILURE, reason));
        };
        let of = text!("crate ", name);
        let named = member(declared, "targets", &of)?;
        declared_targets.extend(strings(named, text!("the targets of ", of))?);
        let ignores = member(declared, "ignored", &of)?;
        declared_ignored.extend(members(ignores, text!("the ignored map of ", of))?);
        if let Value::Object(declared) = declared
            && let Some(witnesses) = declared.get("required")
        {
            required.extend(members(witnesses, text!("the required map of ", of))?);
        }
    }
    if let Some(entry) = entry {
        let ignores = member(entry, "ignored", "the entry")?;
        declared_ignored.extend(members(ignores, "the entry's ignored map")?);
        let witnesses = member(entry, "required", "the entry")?;
        required = members(witnesses, "the entry's required map")?.collect();
    }
    if !targets.is_empty() {
        let named = set(targets);
        let unknown = outside(&named, &declared_targets);
        if !unknown.is_empty() {
            let found = text!("targets ", list(unknown), " are not declared for crates ");
            return Err(refused(TOOL_FAILURE, text!(found, list(crates))));
        }
        declared_targets = named;
    }
    let (listing, ignored) = (Targets::of(listing), Targets::of(ignored));
    let mut report = Object::new();
    if listing.total() == 0 {
        let reason = Text::from("the --list listing holds no tests");
        return Err(Reported::refused(ZERO_SELECTION, reason, &report));
    }
    let listed = listing.keys();
    for (words, found) in [
        (
            "declared targets absent from the --list listing ",
            outside(&declared_targets, &listed),
        ),
        (
            "the --list listing holds undeclared targets ",
            outside(&listed, &declared_targets),
        ),
        (
            "the --ignored listing names targets absent from --list ",
            outside(&ignored.keys(), &listed),
        ),
    ] {
        if !found.is_empty() {
            let reason = text!(words, list(found));
            return Err(Reported::refused(INVENTORY_MISMATCH, reason, &report));
        }
    }
    check_ignored_capture(&listing, &ignored, &report)?;
    check_one_target(ordinary, crates, &listing, &ignored, &report)?;
    let mut witnesses: BTreeMap<&Text, Witnesses<'_>> = BTreeMap::new();
    let mut identities = Identities::new();
    let (mut listed_tests, mut ignored_tests) = (0usize, 0usize);
    for (target, names) in &listing.0 {
        let mut expected = match declared_ignored.get(target) {
            Some(tests) => strings(tests, text!("the ignores of ", target))?,
            None => Vec::new(),
        };
        if let Some(required) = required.get(target) {
            let (kept, compiled) = built(target, names, required, &expected, arch, &report)?;
            witnesses.insert(target, kept);
            expected = compiled;
        }
        let mut counts = Object::new();
        counts.insert("listed", count(names.len()));
        counts.insert("runnable", difference(names.len(), expected.len()));
        counts.insert("declared_ignored", count(expected.len()));
        report.insert(target.clone(), Value::Object(counts));
        let listed_ignored = ignored
            .names(target)
            .expect("the capture check found each listed target in the --ignored listing");
        check_ignores(target, names, listed_ignored, &expected, &report)?;
        let ignores = set(expected.iter().copied());
        let identity = Identity {
            runnable: owned(outside(&set(names), &ignores))?,
            ignored: owned(ignores)?,
        };
        identities.push((key(target)?, identity));
        listed_tests += names.len();
        ignored_tests += expected.len();
    }
    if listed_tests == ignored_tests {
        let reason = Text::from("the --list listing holds no runnable tests");
        return Err(Reported::refused(ZERO_SELECTION, reason, &report));
    }
    for (target, required) in &witnesses {
        let name = key(target)?;
        let identity = identity_of(&identities, &name)
            .expect("the loop above wrote an identity for each listed target");
        let found = check_witnesses(target, &identity.runnable, required, &report)?;
        if let Some(Value::Object(counts)) = report.get_mut(&name) {
            counts.insert("witnesses", Value::Object(found));
        }
    }
    Ok((report, identities))
}

fn members(value: &Value, of: impl Piece) -> Result<impl Iterator<Item = (&Text, &Value)>, Error> {
    Ok(object(value, of)?.iter().map(|(key, member)| (key, member)))
}

/// `judge_asan` judges the sanitized lane's listings as [`judge_ordinary`] judges the targets of the
/// inventory's `asan` entry, with that entry's ignores and required witnesses, over the crates that
/// declare one of those targets, in sorted order.
///
/// # Errors
///
/// Those of [`judge_ordinary`], and [`Error::Fault`] for an `asan` entry or a crate the judge cannot
/// read.
pub fn judge_asan(
    inventory: &Value,
    listing: &Listing,
    ignored: &Listing,
) -> Result<(Object, Identities), Reported> {
    let asan = member(inventory, "asan", INVENTORY)?;
    let ordinary = member(inventory, "ordinary", INVENTORY)?;
    let targets = member(asan, "targets", "the asan entry")?;
    let targets = strings(targets, "the targets of the asan entry")?;
    let sanitized = set(targets.iter().copied());
    let mut crates = Vec::new();
    for (name, declared) in members(ordinary, "the inventory's ordinary cfg")? {
        let of = text!("crate ", name);
        let named = member(declared, "targets", &of)?;
        let named = strings(named, text!("the targets of ", of))?;
        if named.iter().any(|target| sanitized.contains(target)) {
            crates.push(name.clone());
        }
    }
    crates.sort();
    let targets: Vec<Text> = targets.into_iter().cloned().collect();
    judge_ordinary(
        inventory,
        &crates,
        &targets,
        listing,
        ignored,
        Some(asan),
        None,
    )
}

fn selected(listing: &Targets, selection: &[Text]) -> Object {
    let mut counts = Object::new();
    counts.insert("listed", count(listing.total()));
    counts.insert("selected", count(selection.len()));
    counts
}

fn single(target: &Text, counts: &Object) -> Object {
    let mut report = Object::new();
    report.insert(target.clone(), Value::Object(counts.clone()));
    report
}

/// `one_target` refuses an empty `--list` listing as a zero selection, listings of other targets than
/// `target` alone, which the refusal names by `lane`, and an `--ignored` listing without it. It returns
/// the target's listed names and its listed ignores.
fn one_target<'a>(
    lane: &Text,
    target: &Text,
    listing: &'a Targets,
    ignored: &'a Targets,
    report: &Object,
) -> Result<(&'a [Text], &'a [Text]), Reported> {
    if listing.total() == 0 {
        let reason = Text::from("the --list listing holds no tests");
        return Err(Reported::refused(ZERO_SELECTION, reason, report));
    }
    let listed = listing.keys();
    if listed.len() != 1 || !listed.contains(target) {
        let found = text!("the ", lane, " listing spans targets ", list(listed));
        let reason = text!(found, ", declared ", target);
        return Err(Reported::refused(INVENTORY_MISMATCH, reason, report));
    }
    check_ignored_capture(listing, ignored, report)?;
    let names = listing.names(target).expect("the listing names the target");
    let listed_ignored = ignored
        .names(target)
        .expect("the capture check found the target in the --ignored listing");
    Ok((names, listed_ignored))
}

/// `judge_miri` judges the interpreter's listings of its one declared target for the exact IDs
/// `selection`: each is listed and outside the `--ignored` listing, and that listing equals the
/// interpreter's declared ignores. The report holds `listed`, `selected`, `runnable`,
/// `declared_ignored` and `interpreter_ignored` under the target.
///
/// # Errors
///
/// [`Error::Refused`], in this order: with [`ZERO_SELECTION`] when `--list` lists zero tests; with
/// [`INVENTORY_MISMATCH`] for listings of other targets than the declared one; with [`TOOL_FAILURE`]
/// for an `--ignored` listing without the target; and with [`INVENTORY_MISMATCH`] for a selected ID the
/// listing omits, a selected ID the `--ignored` listing names, and ignores that disagree with the
/// declared ones. [`Error::Fault`] for an inventory member the judge cannot read.
pub fn judge_miri(
    inventory: &Value,
    listing: &Listing,
    ignored: &Listing,
    selection: &[Text],
) -> Result<(Object, Identities), Reported> {
    let declared = member(inventory, "miri", INVENTORY)?;
    let target = string(
        member(declared, "target", "the miri cfg")?,
        "the miri target",
    )?;
    let (listing, ignored) = (Targets::of(listing), Targets::of(ignored));
    let mut counts = selected(&listing, selection);
    let report = single(target, &counts);
    let lane = Text::from("miri");
    let (names, listed_ignored) = one_target(&lane, target, &listing, &ignored, &report)?;
    let chosen = set(selection);
    let missing = outside(&chosen, &set(names));
    if !missing.is_empty() {
        let reason = text!(target, " omits selected tests ", list(missing));
        return Err(Reported::refused(INVENTORY_MISMATCH, reason, &report));
    }
    let listed = set(listed_ignored);
    let ignores_selected: Vec<&Text> = chosen.intersection(&listed).copied().collect();
    if !ignores_selected.is_empty() {
        let reason = text!(target, " ignores selected tests ", list(ignores_selected));
        return Err(Reported::refused(INVENTORY_MISMATCH, reason, &report));
    }
    let ignores = member(declared, "ignored", "the miri cfg")?;
    let ignores = strings(ignores, "the ignores of the miri cfg")?;
    check_ignores(target, names, listed_ignored, &ignores, &report)?;
    counts.insert("runnable", count(selection.len()));
    counts.insert("declared_ignored", count(0));
    counts.insert("interpreter_ignored", count(listed_ignored.len()));
    let identity = Identity {
        runnable: owned(chosen)?,
        ignored: BTreeSet::new(),
    };
    Ok((single(target, &counts), vec![(key(target)?, identity)]))
}

/// `judge_scoped` judges the listings of a cfg of [`SCOPED`]: its entry's one target, whose listed
/// ignores hold each of the entry's `tests`.
///
/// # Errors
///
/// Those of [`judge_qualified`], and [`Error::Fault`] for a `cfg` that [`SCOPED`] lacks.
pub fn judge_scoped(
    inventory: &Value,
    cfg: &str,
    listing: &Listing,
    ignored: &Listing,
) -> Result<(Object, Identities), Reported> {
    let Some((_, entry)) = SCOPED.iter().find(|(scoped, _)| *scoped == cfg) else {
        return Err(Error::Fault(text!("no scoped cfg is named ", cfg)).into());
    };
    let of = text!("the ", *entry, " entry");
    let declared = member(inventory, entry, INVENTORY)?;
    let crate_name = member(declared, "crate", &of)?;
    let target = member(declared, "target", &of)?;
    let tests = member(declared, "tests", &of)?;
    let selection: Vec<Text> = strings(tests, text!("the tests of ", of))?
        .into_iter()
        .cloned()
        .collect();
    let selection = Selection {
        lane: &Text::from(cfg),
        crate_name,
        target,
        tests: &selection,
        among_ignored: true,
    };
    judge_selection(inventory, &selection, listing, ignored)
}

/// `judge_qualified` judges the listings of the qualified test lane `lane`: its one target, with every
/// test of its rows among the target's listed ignores where the lane's `ignored` flag is true, and among
/// the other listed tests where it is false. The report holds `listed`, `selected`, `runnable` and
/// `declared_ignored` under the target.
///
/// # Errors
///
/// [`Error::Refused`], in this order: with [`ZERO_SELECTION`] when `--list` lists zero tests; with
/// [`INVENTORY_MISMATCH`] for listings of other targets than the lane's; with [`TOOL_FAILURE`] for an
/// `--ignored` listing without the target; and with [`INVENTORY_MISMATCH`] for ignores that disagree
/// with those declared for the target and for a selected test outside its side of the ignores.
/// [`Error::Fault`] for a lane the inventory lacks, a lane without a crate or a target, and an
/// inventory member the judge cannot read.
pub fn judge_qualified(
    inventory: &Value,
    lane: &Text,
    listing: &Listing,
    ignored: &Listing,
) -> Result<(Object, Identities), Reported> {
    let lanes = member(inventory, "qualified", INVENTORY)?;
    let lanes = object(lanes, "the inventory's qualified map")?;
    let of = text!("qualified lane ", lane);
    let declared = lanes
        .get_text(lane)
        .ok_or_else(|| Error::Fault(text!("the inventory holds no ", of)))?;
    let crate_name = member(declared, "crate", &of)?;
    let target = member(declared, "target", &of)?;
    let selection = Selection {
        lane,
        crate_name,
        target,
        tests: &selection_of(declared)?,
        among_ignored: python::truthy(member(declared, "ignored", &of)?),
    };
    judge_selection(inventory, &selection, listing, ignored)
}

struct Selection<'a> {
    lane: &'a Text,
    crate_name: &'a Value,
    target: &'a Value,
    tests: &'a [Text],
    among_ignored: bool,
}

/// `judge_selection` judges the listings of one target for a lane's exact selection, which lies among
/// the target's listed ignores where `among_ignored` is true and among its other listed tests where it
/// is false.
fn judge_selection(
    inventory: &Value,
    selection: &Selection<'_>,
    listing: &Listing,
    ignored: &Listing,
) -> Result<(Object, Identities), Reported> {
    let Selection { lane, tests, .. } = *selection;
    let target = string(selection.target, text!("the target of the ", lane, " lane"))?;
    let (listing, ignored) = (Targets::of(listing), Targets::of(ignored));
    let mut counts = selected(&listing, tests);
    let report = single(target, &counts);
    let (names, listed_ignored) = one_target(lane, target, &listing, &ignored, &report)?;
    let crate_name = string(
        selection.crate_name,
        text!("the crate of the ", lane, " lane"),
    )?;
    let of = text!("crate ", crate_name);
    let ordinary = member(inventory, "ordinary", INVENTORY)?;
    let declared = object(ordinary, "the inventory's ordinary cfg")?
        .get_text(crate_name)
        .ok_or_else(|| Error::Fault(text!("the inventory holds no ", of)))?;
    let ignores = member(declared, "ignored", &of)?;
    let ignores = object(ignores, text!("the ignored map of ", of))?;
    let expected = match ignores.get_text(target) {
        Some(tests) => strings(tests, text!("the ignores of ", target))?,
        None => Vec::new(),
    };
    check_ignores(target, names, listed_ignored, &expected, &report)?;
    let listed = set(listed_ignored);
    let side: BTreeSet<&Text> = if selection.among_ignored {
        listed
    } else {
        outside(&set(names), &listed).into_iter().collect()
    };
    let chosen = set(tests);
    let absent = outside(&chosen, &side);
    if !absent.is_empty() {
        let kind = if selection.among_ignored {
            "ignored"
        } else {
            "runnable"
        };
        let reason = text!(target, " lists no ", kind, " tests ", list(absent));
        return Err(Reported::refused(INVENTORY_MISMATCH, reason, &report));
    }
    counts.insert("runnable", count(tests.len()));
    counts.insert("declared_ignored", count(0));
    let identity = Identity {
        runnable: owned(chosen)?,
        ignored: BTreeSet::new(),
    };
    Ok((single(target, &counts), vec![(key(target)?, identity)]))
}

/// `Members` holds a report's members in order while a run judge writes counts into them.
struct Members(Vec<(Text, Value)>);

impl Members {
    fn of(report: Object) -> Self {
        Self(report.into_members().collect())
    }

    fn object(&self) -> Object {
        let mut report = Object::new();
        for (target, counts) in &self.0 {
            report.insert(target.clone(), counts.clone());
        }
        report
    }

    fn into_object(self) -> Object {
        let mut report = Object::new();
        for (target, counts) in self.0 {
            report.insert(target, counts);
        }
        report
    }

    fn refused(&self, code: i32, reason: Text) -> Reported {
        Reported::refused(code, reason, &self.object())
    }

    fn mismatch(&self, reason: Text) -> Reported {
        self.refused(EXECUTION_MISMATCH, reason)
    }
}

fn count_of<'a>(counts: &'a Value, key: &str, target: &Text) -> Result<&'a Integer, Error> {
    let of = text!("the report's entry of ", target);
    integer(
        member(counts, key, &of)?,
        text!("the ", key, " count of ", target),
    )
}

/// `check_outcomes` holds the outcomes of `target`, its text's lines or its record's, to its summary's
/// counts and to its identity: no failed outcome, as many `ok` outcomes as `executed` and as many
/// `ignored` outcomes as `observed`, and then the `ok` names equal to the identity's runnable names and
/// the `ignored` names equal to its ignored ones. For a summary whose names are a record's, a count
/// refusal also lists the identity's names that the record lacks.
fn check_outcomes(
    target: &Text,
    (executed, observed): (&Integer, &Integer),
    summary: &Summary,
    identity: &Identity,
    members: &Members,
) -> Result<(), Reported> {
    if !summary.failed_names().is_empty() {
        let mut failed: Vec<&str> = summary.failed_names().iter().map(String::as_str).collect();
        failed.sort_unstable();
        let reason = text!(target, " reports failed outcomes ", list_of(failed));
        return Err(members.mismatch(reason));
    }
    let partitions = [
        ("executed", summary.ok(), executed, &identity.runnable),
        (
            "ignored",
            summary.ignored_names(),
            observed,
            &identity.ignored,
        ),
    ];
    for (verb, names, counted, expected) in partitions {
        if Integer::from(names.len()) != *counted {
            let found = text!(target, " reports ", names.len(), " ", verb);
            let mut reason = text!(found, " outcomes for a summary of ", counted);
            if summary.recorded() {
                let named: BTreeSet<&str> = names.iter().map(String::as_str).collect();
                let listed = expected.iter().map(String::as_str);
                let lacking = listed.filter(|name| !named.contains(name));
                reason = text!(reason, "; its record lacks ", list_of(lacking));
            }
            return Err(members.mismatch(reason));
        }
    }
    for (verb, names, _, expected) in partitions {
        let named: BTreeSet<&str> = names.iter().map(String::as_str).collect();
        let stray: Vec<&str> = named
            .iter()
            .copied()
            .filter(|name| !expected.contains(*name))
            .collect();
        if !stray.is_empty() {
            let words = " tests outside the listing ";
            let reason = text!(target, " ", verb, words, list_of(stray));
            return Err(members.mismatch(reason));
        }
        let missing: Vec<&str> = expected
            .iter()
            .map(String::as_str)
            .filter(|name| !named.contains(name))
            .collect();
        if !missing.is_empty() {
            let reason = text!(target, " omits listed ", verb, " tests ", list_of(missing));
            return Err(members.mismatch(reason));
        }
    }
    Ok(())
}

/// `executed_modules` counts, for each module of the `runnable_modules` of a target's `witnesses`, the
/// distinct `ok` names of `summary` under the module.
fn executed_modules(witnesses: &Value, summary: &Summary, target: &Text) -> Result<Object, Error> {
    let of = text!("the witnesses entry of ", target);
    let modules = member(witnesses, "runnable_modules", &of)?;
    let unread = || {
        Error::Fault(text!(
            "the runnable_modules of ",
            target,
            " name no modules"
        ))
    };
    let listed = python::iterated(modules).ok_or_else(unread)?.into_owned();
    let listed = Value::Array(listed);
    let modules = strings(&listed, text!("the runnable_modules of ", target))?;
    let passed: BTreeSet<&str> = summary.ok().iter().map(String::as_str).collect();
    Ok(module_counts(passed.iter().copied(), modules))
}

/// `run` judges the summaries of a run against `members`, the report of the run's listing. It first
/// writes `executed`, `failed`, `observed_ignored` and `filtered` into each target's counts, in the
/// report's order, from the target's [`Summary`], and requires one summary line of each target outside
/// the `doc:` prefix. It then holds each target, in the same order, to its `runnable` and
/// `declared_ignored` counts and to its identity, and writes `executed_modules` into the target's
/// `witnesses` when the count and identity checks pass. An `unfiltered` run filters out no test. The
/// exit code is the last check.
fn run(
    mut members: Members,
    identities: &Identities,
    summaries: &[(Text, &Summary)],
    exit: &Integer,
    unfiltered: bool,
) -> Result<Members, Reported> {
    let of = |target: &Text| {
        let found = summaries.iter().find(|(name, _)| name == target);
        found.map(|(_, summary)| *summary)
    };
    let doc = Text::from(DOC_PREFIX);
    let mut judged = Vec::with_capacity(members.0.len());
    for at in 0..members.0.len() {
        let target = members.0[at].0.clone();
        let Some(summary) = of(&target) else {
            return Err(members.mismatch(text!(target, " produced no summary")));
        };
        if summary.lines() != 1 && !target.starts_with(&doc) {
            let failed: BTreeSet<&str> =
                summary.failed_names().iter().map(String::as_str).collect();
            let reason = if failed.is_empty() {
                text!(target, " produced ", summary.lines(), " summaries")
            } else {
                text!(target, " reports failed outcomes ", list_of(failed))
            };
            return Err(members.mismatch(reason));
        }
        let Value::Object(counts) = &mut members.0[at].1 else {
            let sentence = text!("the report's entry of ", target, " is no object");
            return Err(Error::Fault(sentence).into());
        };
        let executed = Integer::sum([summary.passed(), summary.failed()]).ok_or_else(|| {
            let counts = text!("the passed and failed counts of ", target);
            Error::Fault(text!(counts, " sum past ", MAX_INTEGER_DIGITS, " digits"))
        })?;
        counts.insert("executed", Value::Integer(executed.clone()));
        counts.insert("failed", Value::Integer(summary.failed().clone()));
        counts.insert(
            "observed_ignored",
            Value::Integer(summary.ignored().clone()),
        );
        counts.insert("filtered", Value::Integer(summary.filtered().clone()));
        judged.push((executed, summary));
    }
    let listed: BTreeSet<&Text> = members.0.iter().map(|(target, _)| target).collect();
    let stray = outside(&summaries.iter().map(|(name, _)| name).collect(), &listed);
    if !stray.is_empty() {
        let reason = text!("summaries from unlisted targets ", list(stray));
        return Err(members.mismatch(reason));
    }
    let zero = Integer::from(0u64);
    for (at, (executed, summary)) in judged.iter().enumerate() {
        let (target, counts) = (&members.0[at].0, &members.0[at].1);
        if *summary.failed() != zero {
            let reason = text!(target, " failed ", summary.failed(), " tests");
            return Err(members.mismatch(reason));
        }
        let runnable = count_of(counts, "runnable", target)?;
        if executed != runnable {
            let found = text!(target, " executed ", executed, " of ", runnable);
            return Err(members.mismatch(text!(found, " runnable tests")));
        }
        let declared = count_of(counts, "declared_ignored", target)?;
        if summary.ignored() != declared {
            let found = text!(target, " ignored ", summary.ignored());
            return Err(members.mismatch(text!(found, ", declared ", declared)));
        }
        if unfiltered && *summary.filtered() != zero {
            let reason = text!(target, " filtered out ", summary.filtered(), " tests");
            return Err(members.mismatch(reason));
        }
        let identity = target
            .to_str()
            .and_then(|name| identity_of(identities, name));
        let identity = identity
            .ok_or_else(|| Error::Fault(text!("the identities name no target ", target)))?;
        let tallies = (executed, summary.ignored());
        check_outcomes(target, tallies, summary, identity, &members)?;
        let witnesses = match counts {
            Value::Object(counts) => counts.get("witnesses"),
            _ => None,
        };
        let modules = witnesses
            .map(|witnesses| executed_modules(witnesses, summary, target))
            .transpose()?;
        if let Some(modules) = modules
            && let Value::Object(counts) = &mut members.0[at].1
            && let Some(Value::Object(witnesses)) = counts.get_mut("witnesses")
        {
            witnesses.insert("executed_modules", Value::Object(modules));
        }
    }
    if *exit != zero {
        return Err(members.mismatch(text!("the run exited ", exit)));
    }
    Ok(members)
}

/// `judge_run` judges a run's `summaries`, as [`parse_summaries`] returns them, against `report` and
/// `identities`, which a listing judge returned for the run's listings, and returns the report with the
/// run's counts: `executed`, `failed`, `observed_ignored` and `filtered` for each target, and
/// `executed_modules` in a target's `witnesses`. `exit` is the run's exit code, and an `unfiltered` run
/// names no filter.
///
/// # Errors
///
/// [`Error::Refused`] with [`EXECUTION_MISMATCH`] and the report as written by then, in this order: for
/// the first target of the report without a summary, or with other than one summary line where its name
/// lacks the `doc:` prefix; for summaries of targets the report lacks; target by target, for a failed
/// count other than zero, an executed count other than `runnable`, an ignored count other than
/// `declared_ignored`, a filtered count other than zero in an `unfiltered` run, a `FAILED` outcome,
/// outcome lines that disagree in number with the summary, and `ok` or `ignored` names other than the
/// identity's; and for an exit code other than zero. [`Error::Fault`] for a report or identities the
/// judge cannot read and for a sum of more than [`MAX_INTEGER_DIGITS`] digits.
pub fn judge_run(
    report: Object,
    identities: &Identities,
    summaries: &[(String, Summary)],
    exit: &Integer,
    unfiltered: bool,
) -> Result<Object, Reported> {
    let summaries: Vec<(Text, &Summary)> = summaries
        .iter()
        .map(|(target, summary)| (Text::from(target.as_str()), summary))
        .collect();
    let judged = run(
        Members::of(report),
        identities,
        &summaries,
        exit,
        unfiltered,
    )?;
    Ok(judged.into_object())
}

/// `share_of` places the test `id` in one of `count` shares, numbered from 0: the last byte of the SHA-256
/// of the ID's UTF-8 bytes, modulo `count`. It panics for a `count` of 0.
pub(crate) fn share_of(id: &str, count: usize) -> usize {
    let digest = Sha256::digest(id.as_bytes());
    usize::from(digest[digest.len() - 1]) % count
}

/// `join_shares` joins the calls that ran `target` in `count` shares, 2 or more, into the summary that one
/// call of the whole target prints, so [`judge_run`] judges the run as one whole run. `summaries` are
/// [`parse_summaries`]' for `run`, the one text of all calls. The target's summary line at
/// place `share`, counted from 0 in the text's order, is of the call that named the listed tests, runnable
/// and ignored, that [`share_of`] places in `share`. A failed test and an outcome behind the last
/// summary line pass the join and are `judge_run`'s to refuse. The other targets' summaries stay as they
/// are. A reason writes a test's name, a path and an unlisted target as [`python::repr`] writes a string.
///
/// The programs are compared by the paths of their `Running` lines, whole, where [`super::recorded`]
/// compares file names, the keys of its records. Two builds that stood at one path one
/// after the other, or that two checkouts print as one relative path, read as one program.
///
/// # Errors
///
/// [`Error::Refused`] with `report`: with [`TOOL_FAILURE`] where `identities` lack the target; then with
/// [`EXECUTION_MISMATCH`], in this order, for another count of summary lines than `count`, none among
/// them; for a line anywhere in `run` that opens as a `Running` line and names no target, since the
/// program it starts can be one of the target; for two programs of the target; for a share whose text
/// does not open at one `Running` line of its own, and for such a line behind the last share; for a
/// runnable test with an outcome in no share; for a test with two outcomes; for an outcome outside its
/// share's tests; for an ignored test with no outcome; for a summary line whose passed, failed or ignored
/// count differs from its share's outcomes, or whose filtered count differs from the listed tests outside
/// the share; and for a share with no test.
pub(super) fn join_shares(
    report: &Object,
    identities: &Identities,
    run: &Text,
    mut summaries: Vec<(String, Summary)>,
    (target, count): (&str, usize),
) -> Result<Vec<(String, Summary)>, Reported> {
    let mismatch = |words: Text| {
        let reason = text!(target, words);
        Reported::refused(EXECUTION_MISMATCH, reason, report)
    };
    let share = |share: usize| text!("share ", share, " of ", count);
    let quote = |name: &str| Text::from(name).repr();
    let Some(identity) = identity_of(identities, target) else {
        let reason = text!(
            "--shares names ",
            quote(target),
            ", a target absent from --list"
        );
        return Err(Reported::refused(TOOL_FAILURE, reason, report));
    };
    let at = summaries.iter().position(|(name, _)| name == target);
    let lines = at.map_or(0, |at| summaries[at].1.lines());
    let Some(at) = at.filter(|_| lines == count) else {
        let words = text!(" produced ", lines, " summaries for ", count, " shares");
        return Err(mismatch(words));
    };
    if let Some(line) = unnamed_start(run) {
        return Err(mismatch(text!(
            ": the line ",
            line.repr(),
            " names no target"
        )));
    }
    let programs = summaries[at].1.programs();
    if let Some(other) = programs.iter().find(|program| **program != programs[0]) {
        let both = text!(": the programs ", quote(programs[0]), " and ", quote(other));
        return Err(mismatch(text!(both, " are both started for one target")));
    }
    let sections = summaries[at].1.sections();
    if let Some(place) = sections.iter().position(|section| !section.opened) {
        let words = text!(
            ": ",
            share(place),
            " does not open at one `Running` line of its own"
        );
        return Err(mismatch(words));
    }
    if programs.len() > count {
        let words = text!(
            " has ",
            programs.len(),
            " `Running` lines for ",
            count,
            " shares"
        );
        return Err(mismatch(words));
    }
    let mut held: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (place, section) in sections.iter().enumerate() {
        for name in section.names.into_iter().flatten() {
            held.entry(name).or_default().push(place);
        }
    }
    let lacks = |name: &&String| !held.contains_key(name.as_str());
    if let Some(name) = identity.runnable.iter().find(lacks) {
        let of = share(share_of(name, count));
        let lost = text!(": no share holds an outcome of ", quote(name));
        return Err(mismatch(text!(lost, ", a test of ", of)));
    }
    if let Some((name, shares)) = held.iter().find(|(_, shares)| shares.len() > 1) {
        let words = if shares[0] == shares[1] {
            text!(": ", share(shares[0]), " holds two outcomes of ")
        } else {
            let both = text!(share(shares[0]), " and ", share(shares[1]));
            text!(": ", both, " each hold an outcome of ")
        };
        return Err(mismatch(text!(words, quote(name))));
    }
    let listed = |name: &str| identity.runnable.contains(name) || identity.ignored.contains(name);
    for (name, shares) in &held {
        let owner = share_of(name, count);
        if listed(name) && owner == shares[0] {
            continue;
        }
        let words = text!(": ", share(shares[0]), " holds an outcome of ");
        let words = text!(words, quote(name));
        return Err(mismatch(if listed(name) {
            text!(words, ", a test of ", share(owner))
        } else {
            text!(words, ", which --list lacks")
        }));
    }
    if let Some(name) = identity.ignored.iter().find(lacks) {
        let words = text!(
            ": ",
            share(share_of(name, count)),
            " lacks its ignored test "
        );
        return Err(mismatch(text!(words, quote(name))));
    }
    // By the checks above `held` holds the listed tests and no other name, each in one section.
    for (place, section) in sections.iter().enumerate() {
        let [ok, failed, ignored] = section.names.map(<[String]>::len);
        let filtered = held.len() - (ok + failed + ignored);
        let words = ["passed", "failed", "ignored", "filtered out"];
        let expected = [ok, failed, ignored, filtered];
        for ((word, counted), expected) in words.iter().zip(section.counts).zip(expected) {
            if *counted != Integer::from(expected) {
                let found = text!(": ", share(place), " counts ", counted, " tests ", *word);
                return Err(mismatch(text!(found, ", expected ", expected)));
            }
        }
    }
    let empty = |section: &Section<'_>| section.names.iter().all(|names| names.is_empty());
    if let Some(place) = sections.iter().position(empty) {
        return Err(mismatch(text!(": ", share(place), " holds no test")));
    }
    let summary = std::mem::replace(&mut summaries[at].1, new_summary());
    summaries[at].1 = summary.joined();
    Ok(summaries)
}

/// A run of exact IDs filters out every listed test outside its selection, so each target's `filtered`
/// count equals its `listed` count less its `selected` count.
///
/// # Errors
///
/// [`Error::Refused`] with [`EXECUTION_MISMATCH`] and `report` for the first target with another
/// filtered count. [`Error::Fault`] for counts the check cannot read and for a difference of more than
/// [`MAX_INTEGER_DIGITS`] digits.
pub fn check_scoped_filter(report: &Object) -> Result<(), Reported> {
    for (target, counts) in report.iter() {
        let listed = count_of(counts, "listed", target)?;
        let selected = count_of(counts, "selected", target)?;
        let expected = Integer::sum([listed, &negated(selected)]).ok_or_else(|| {
            let counts = text!("the listed and selected counts of ", target);
            Error::Fault(text!(
                counts,
                " differ past ",
                MAX_INTEGER_DIGITS,
                " digits"
            ))
        })?;
        let filtered = count_of(counts, "filtered", target)?;
        if *filtered != expected {
            let found = text!(target, " filtered out ", filtered, " tests");
            let reason = text!(found, ", expected ", expected);
            return Err(Reported::refused(EXECUTION_MISMATCH, reason, report));
        }
    }
    Ok(())
}

/// A Loom run holds one summary, under the binary that `report` names as the `target` of `module`.
/// `loom_summaries` returns that summary under the module's name, the key of the module's report and
/// identity.
///
/// # Errors
///
/// [`Error::Refused`] with [`EXECUTION_MISMATCH`] and `report` for summaries of another target or of
/// several, and for a summary of other than one line; the reason names each target with its count of
/// summary lines. [`Error::Fault`] for a report without the module or its `target` string, and for a
/// module whose name holds a lone surrogate.
pub fn loom_summaries(
    summaries: &[(String, Summary)],
    module: &Text,
    report: &Object,
) -> Result<Vec<(String, Summary)>, Reported> {
    let counts = report
        .get_text(module)
        .ok_or_else(|| Error::Fault(text!("the report holds no module ", module)))?;
    let of = text!("the report's entry of ", module);
    let target = string(
        member(counts, "target", &of)?,
        text!("the target of ", module),
    )?;
    let summary = summaries.iter().find(|(name, _)| *target == name.as_str());
    match summary {
        Some((_, summary)) if summaries.len() == 1 && summary.lines() == 1 => {
            Ok(vec![(key(module)?, summary.clone())])
        }
        _ => {
            let mut found = Object::new();
            for (name, summary) in summaries {
                found.insert(name.as_str(), count(summary.lines()));
            }
            let found = python::repr(&Value::Object(found));
            let words = text!("a loom run needs one summary from ", target);
            let reason = text!(words, ", found ", found);
            Err(Reported::refused(EXECUTION_MISMATCH, reason, report))
        }
    }
}

/// `scalars` returns the part of `line` before its first lone surrogate.
fn scalars(line: &Text) -> &str {
    let bytes = line.as_bytes();
    match std::str::from_utf8(bytes) {
        Ok(line) => line,
        Err(error) => std::str::from_utf8(&bytes[..error.valid_up_to()])
            .expect("the bytes before the first invalid one are UTF-8"),
    }
}

/// `judge_sweep` checks each seed's output against `report` and `identities`. A stripped line that
/// [`TRYING_SEED`] matches opens the block of its seed, and each later line up to the next such line
/// joins the block. The seeds of the blocks must run from 0 to `seeds` less one, in order.
/// `judge_sweep` checks each block as one run of the report's first target with exit code 0: the block
/// contains the target's single summary and filters out every listed test outside the selection. The
/// returned report holds, under that target, `executed` summed over the blocks, `seeds`, and `failed`
/// and `observed_ignored` of 0.
///
/// # Errors
///
/// `judge_sweep` returns [`Error::Refused`] with `report` and [`TOOL_FAILURE`] when a stripped line
/// contains `unsupported operation`. Otherwise, `judge_sweep` checks [`FAILING_SEED`] against the
/// stripped line's text before its first lone surrogate and returns [`EXECUTION_MISMATCH`] on a match.
/// After scanning the lines, `judge_sweep` returns [`EXECUTION_MISMATCH`] for a seed sequence that
/// differs from the declared sequence, for the first block with a target header, for the first block
/// the run judge refuses, with `seed N: ` before that refusal's reason, and for an `exit` other than
/// zero. A refusal or fault of [`parse_summaries`] on a block passes through with an empty report.
/// `judge_sweep` returns [`Error::Fault`] for a report without a target or with counts the judge cannot
/// read, and for a seed or a sum of more than [`MAX_INTEGER_DIGITS`] digits.
pub fn judge_sweep(
    text: &Text,
    seeds: &Integer,
    report: Object,
    identities: &Identities,
    exit: &Integer,
) -> Result<Object, Reported> {
    let mut members = Members::of(report);
    let Some((target, _)) = members.0.first() else {
        return Err(Error::Fault(Text::from("the report names no target")).into());
    };
    let target = target.clone();
    let unsupported = Text::from(UNSUPPORTED);
    let mut blocks: Vec<(Integer, Vec<Text>)> = Vec::new();
    for line in text.splitlines() {
        let stripped = line.strip();
        if stripped.contains(&unsupported) {
            let reason = text!("the interpreter met an ", stripped);
            return Err(members.refused(TOOL_FAILURE, reason));
        }
        if let Some(failing) = FAILING_SEED.captures(scalars(&stripped)) {
            return Err(members.mismatch(text!("seed ", &failing[1], " failed")));
        }
        let trying = stripped
            .to_str()
            .and_then(|line| TRYING_SEED.captures(line));
        if let Some(trying) = trying {
            let seed = python::decimal(&trying[1]).map_err(|error| {
                Error::Fault(text!("a seed of the run reads as no integer: ", error))
            })?;
            blocks.push((seed, Vec::new()));
        } else if let Some((_, lines)) = blocks.last_mut() {
            lines.push(line);
        }
    }
    let zero = Integer::from(0u64);
    let declared = seeds.max(&zero);
    let in_order = blocks
        .iter()
        .enumerate()
        .all(|(at, (seed, _))| *seed == Integer::from(at));
    if !in_order || Integer::from(blocks.len()) != *declared {
        let shown = |seeds: &[(Integer, Vec<Text>)]| {
            let seeds = seeds.iter().map(|(seed, _)| Value::Integer(seed.clone()));
            python::repr(&Value::Array(seeds.collect()))
        };
        let first = shown(&blocks[..blocks.len().min(3)]);
        let last = shown(&blocks[blocks.len().saturating_sub(3)..]);
        let found = text!("the run covered seeds ", first, "..", last);
        let reason = text!(found, " (", blocks.len(), "), declared 0..", seeds);
        return Err(members.mismatch(reason));
    }
    let mut executions = Integer::from(0u64);
    for (seed, lines) in &blocks {
        let Some((_, Value::Object(counts))) = members.0.first() else {
            let sentence = text!("the report's entry of ", target, " is no object");
            return Err(Error::Fault(sentence).into());
        };
        let summaries = parse_summaries(&Text::join("\n", lines))?;
        let mut stray: Vec<&str> = summaries
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| *name != DEFAULT_TARGET)
            .collect();
        stray.sort_unstable();
        if !stray.is_empty() {
            let found = text!("seed ", seed, " reports other targets ", list_of(stray));
            return Err(members.mismatch(found));
        }
        let empty = new_summary();
        let summary = summaries
            .iter()
            .find(|(name, _)| name == DEFAULT_TARGET)
            .map_or(&empty, |(_, summary)| summary);
        let block = Members(vec![(target.clone(), Value::Object(counts.clone()))]);
        let seeded = |members: &Members, refused: Reported| match refused.error {
            Error::Refused(refusal) => {
                let reason = text!("seed ", seed, ": ", refusal.reason());
                members.refused(refusal.code(), reason)
            }
            Error::Fault(_) => refused,
        };
        let judged = run(
            block,
            identities,
            &[(target.clone(), summary)],
            &zero,
            false,
        )
        .map_err(|refused| seeded(&members, refused))?
        .into_object();
        // Each block starts with a copy of the report's counts and copies its judged `witnesses`
        // back, so the modules a block executes stand in the report from that block on.
        if let Some(Value::Object(counts)) = judged.get_text(&target)
            && let Some(witnesses) = counts.get("witnesses")
            && let Some((_, Value::Object(held))) = members.0.first_mut()
        {
            held.insert("witnesses", witnesses.clone());
        }
        check_scoped_filter(&judged).map_err(|refused| seeded(&members, refused))?;
        let executed = [&executions, summary.passed(), summary.failed()];
        executions = Integer::sum(executed).ok_or_else(|| {
            let counts = text!("the executed counts of ", target);
            Error::Fault(text!(counts, " sum past ", MAX_INTEGER_DIGITS, " digits"))
        })?;
    }
    if *exit != zero {
        return Err(members.mismatch(text!("the run exited ", exit)));
    }
    let Some((_, Value::Object(counts))) = members.0.first_mut() else {
        let sentence = text!("the report's entry of ", target, " is no object");
        return Err(Error::Fault(sentence).into());
    };
    counts.insert("executed", Value::Integer(executions));
    counts.insert("seeds", Value::Integer(seeds.clone()));
    counts.insert("failed", count(0));
    counts.insert("observed_ignored", count(0));
    Ok(members.into_object())
}

#[cfg(test)]
#[path = "judges_tests.rs"]
mod tests;
