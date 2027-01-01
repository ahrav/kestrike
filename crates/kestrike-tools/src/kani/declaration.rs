//! The declaration's reader expands each band family into harnesses and checks every member the judge
//! rests a credit on; the profiles and their batch cut derive from it alone.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use super::built::batch_record;
use super::{EXPECTED, FIELD_SENSITIVITY, INVENTORY, KINDS, RUN_RECORD, VERUS};
use crate::genmc::refusal::{Error, lookup, member, read_json, string, tool_failure};
use crate::json::{Integer, Object, Value};
use crate::python::{repr, str_of};
use crate::text::Text;
use crate::verus::declaration::source_names;

/// One declared harness: its cover count of at least 1, its unreachable-check count, 0 where the
/// declaration pins none, and its count of checks, which [`declaration`] asks of every harness and
/// [`declaration_with_unlisted`] of none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Harness {
    pub covers: Integer,
    pub unreachable: Integer,
    pub checks: Option<Integer>,
}

/// A declaration [`declaration`] accepted. `declared` is the document as read; the other members
/// derive from it. `harnesses` holds every single and band harness by name, and `profiles` the `pr`
/// profile's listed names and the `scheduled` profile's other harnesses, each sorted. `gaps` holds
/// each family that declares gaps, in the declaration's order of families.
#[derive(Clone, Debug)]
pub struct Declaration {
    pub declared: Value,
    pub kani: String,
    pub package: Option<Value>,
    pub cbmc: Vec<String>,
    pub sources: Vec<Text>,
    pub harnesses: BTreeMap<String, Harness>,
    pub profiles: BTreeMap<String, Vec<String>>,
    pub budgets: BTreeMap<String, Integer>,
    pub weights: BTreeMap<String, Integer>,
    pub gaps: Vec<(String, Vec<(Value, Value)>)>,
    pub closures: BTreeMap<String, Vec<String>>,
    pub trusts: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchFiles {
    pub argv: String,
    pub txt: String,
    pub exit: String,
}

impl BatchFiles {
    /// The three names in the order of [`KINDS`].
    pub fn names(&self) -> [&str; 3] {
        [&self.argv, &self.txt, &self.exit]
    }

    pub fn stem(&self) -> &str {
        self.txt.strip_suffix(".txt").unwrap_or(&self.txt)
    }
}

/// `declaration` reads `verification/kani/expected.json` under `top` and the Verus declaration and
/// trust inventory beside it, and checks that every harness is in exactly one of `compared` and
/// `argument_only` and has its count in `checks`.
///
/// # Errors
///
/// A tool failure names the first rule the declaration breaks.
pub fn declaration(top: &Path) -> Result<Declaration, Error> {
    load(top, true)
}

/// `declaration_with_unlisted` reads the declaration as [`declaration`] does and accepts a harness
/// that `compared` and `argument_only` leave out or that has no count in `checks`, so a comparison runs
/// for a harness before a list names it and gives its count.
///
/// # Errors
///
/// A tool failure names the first rule the declaration breaks.
pub fn declaration_with_unlisted(top: &Path) -> Result<Declaration, Error> {
    load(top, false)
}

fn load(top: &Path, comparison: bool) -> Result<Declaration, Error> {
    let declared = read_json(&top.join(EXPECTED))?;
    let sources = source_names(&declared)
        .ok_or_else(|| {
            tool_failure("the declaration's sources must be a list of repository paths".to_owned())
        })?
        .into_iter()
        .cloned()
        .collect();
    let singles = object(member(&declared, "singles")?, "singles")?;
    let families = object(member(&declared, "families")?, "families")?;
    let mut covers: Vec<(String, Value)> = Vec::new();
    for (name, count) in singles.iter() {
        covers.push((utf8(name)?, count.clone()));
    }
    for (family, spec) in families.iter() {
        for band in list(member(spec, "bands")?, "bands")?.iter() {
            let (lo, hi) = pair(band)?;
            let count = member(spec, "covers")?.clone();
            let module = str_of(member(spec, "module")?);
            let name = format!("{module}::{family}_units_{}_{}", str_of(&lo), str_of(&hi));
            covers.push((name, count));
        }
    }
    let spelled = covers.len();
    let named: BTreeMap<String, Value> = covers.into_iter().collect();
    if named.len() != spelled {
        return Err(tool_failure(
            "the declaration names a harness twice".to_owned(),
        ));
    }
    if let Some((name, count)) = named.iter().find(|(_, count)| positive(count).is_none()) {
        return Err(tool_failure(format!(
            "{name} declares {} covers; every harness needs at least 1",
            repr(count)
        )));
    }
    let pinned = counts(
        &declared,
        &named,
        "unreachable",
        "the unreachable pin",
        "a pin",
    )?;
    let checks = counts(&declared, &named, "checks", "the check count of", "a count")?;
    let harnesses: BTreeMap<String, Harness> = named
        .iter()
        .map(|(name, count)| {
            let harness = Harness {
                covers: positive(count).expect("every cover count is a positive integer"),
                unreachable: pinned
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| Integer::from(0u64)),
                checks: checks.get(name).cloned(),
            };
            (name.clone(), harness)
        })
        .collect();
    let (release, size) = release(&declared)?;
    if comparison {
        check_comparison(&declared, &harnesses)?;
        if let Some((name, _)) = harnesses.iter().find(|(_, held)| held.checks.is_none()) {
            return Err(tool_failure(format!(
                "{name} has no count in checks: run `bash scripts/rust-lane.sh kani-compare {name}`, or for \
                 a harness of argument_only state a count of 1 and run its profile; then \
                 `bash scripts/tool.sh judge-kani counts --evidence DIR` with that run's evidence \
                 directory prints the count"
            )));
        }
    }
    let (gaps, closures, trusts) = closures(top, families)?;
    let mut pr: Vec<String> = list(member(&declared, "pr")?, "pr")?
        .iter()
        .map(|name| string(name, "a pr harness").map(str::to_owned))
        .collect::<Result<_, _>>()?;
    pr.sort();
    let scheduled = harnesses
        .keys()
        .filter(|name| !pr.contains(*name))
        .cloned()
        .collect();
    let profiles = BTreeMap::from([("pr".to_owned(), pr), ("scheduled".to_owned(), scheduled)]);
    let budgets = budgets(&declared, &profiles)?;
    let weights = weights(&declared, &harnesses, &profiles, &budgets)?;
    Ok(Declaration {
        kani: release.to_owned(),
        package: lookup(&declared, "package")?.cloned(),
        cbmc: vec![FIELD_SENSITIVITY.to_owned(), size.to_owned()],
        sources,
        harnesses,
        profiles,
        budgets,
        weights,
        gaps,
        closures,
        trusts,
        declared,
    })
}

/// `counts` reads the declaration's optional `member`, which maps harnesses of `named` to positive counts.
/// A refusal calls one entry `entry` and its kind `kind`.
fn counts(
    declared: &Value,
    named: &BTreeMap<String, Value>,
    member: &str,
    entry: &str,
    kind: &str,
) -> Result<BTreeMap<String, Integer>, Error> {
    let held = match lookup(declared, member)? {
        None => return Ok(BTreeMap::new()),
        Some(Value::Object(held)) => held,
        Some(_) => {
            return Err(tool_failure(format!(
                "the declaration's {member} must map harness names to counts"
            )));
        }
    };
    let mut found = BTreeMap::new();
    for (name, count) in sorted_members(held)? {
        if !named.contains_key(&name) {
            return Err(tool_failure(format!(
                "{entry} {name} names no declared harness"
            )));
        }
        let Some(positive) = positive(&count) else {
            return Err(tool_failure(format!(
                "{entry} {name} is {}; {kind} is a positive count",
                repr(&count)
            )));
        };
        found.insert(name, positive);
    }
    Ok(found)
}

fn release(declared: &Value) -> Result<(&'static str, &'static str), Error> {
    let kani = lookup(declared, "kani")?.cloned().unwrap_or(Value::Null);
    let found = super::COMPARED.iter().find(|(release, _, _)| match &kani {
        Value::String(text) => text == release,
        _ => false,
    });
    let Some((release, _, size)) = found else {
        let releases: Vec<&str> = super::COMPARED
            .iter()
            .map(|(release, _, _)| *release)
            .collect();
        return Err(tool_failure(format!(
            "the declaration's cbmc arguments were compared with and without under Kani {}, not {}; \
             an upgrade repeats that comparison before it keeps them",
            releases.join(", "),
            repr(&kani)
        )));
    };
    let wanted = Value::Array(vec![
        Value::String(Text::from(FIELD_SENSITIVITY)),
        Value::String(Text::from(*size)),
    ]);
    if lookup(declared, "cbmc")?.is_none_or(|cbmc| !crate::python::equal(cbmc, &wanted)) {
        return Err(tool_failure(format!(
            "the declaration's cbmc arguments must be {FIELD_SENSITIVITY} {size}, the list compared \
             with and without under Kani {release}; another size repeats that comparison before the \
             declaration names it"
        )));
    }
    Ok((release, size))
}

/// `check_comparison` refuses a declaration whose harnesses are not each in exactly one of
/// `compared`, the harnesses whose runs with and without the `cbmc` arguments the comparison
/// accepted, and `argument_only`, which gives each harness that verifies only with them the figures
/// of the run without them that ran out of memory or time.
fn check_comparison(declared: &Value, harnesses: &BTreeMap<String, Harness>) -> Result<(), Error> {
    let listed = match lookup(declared, "compared")? {
        Some(Value::Array(names)) => names
            .iter()
            .map(|name| match name {
                Value::String(name) => name.to_str().map(str::to_owned),
                _ => None,
            })
            .collect::<Option<Vec<String>>>(),
        _ => None,
    };
    let compared = listed
        .filter(|names| names.iter().collect::<BTreeSet<_>>().len() == names.len())
        .ok_or_else(|| {
            tool_failure(
                "the declaration's compared list must hold harness names, each once".to_owned(),
            )
        })?;
    let only = match lookup(declared, "argument_only")? {
        Some(Value::Object(only))
            if only.iter().all(
                |(_, reason)| matches!(reason, Value::String(reason) if !reason.strip().is_empty()),
            ) =>
        {
            only.iter()
                .map(|(name, _)| utf8(name))
                .collect::<Result<Vec<_>, _>>()?
        }
        _ => {
            return Err(tool_failure(
                "the declaration's argument_only map must give each harness the figures of its run \
                 without the cbmc arguments"
                    .to_owned(),
            ));
        }
    };
    let compared: BTreeSet<String> = compared.into_iter().collect();
    let only: BTreeSet<String> = only.into_iter().collect();
    let declared_names: BTreeSet<&String> = harnesses.keys().collect();
    let listed: BTreeSet<&String> = compared.union(&only).collect();
    if let Some(unknown) = listed.difference(&declared_names).next() {
        return Err(tool_failure(format!(
            "{unknown} is listed in compared or argument_only and names no declared harness"
        )));
    }
    if let Some(both) = compared.intersection(&only).next() {
        return Err(tool_failure(format!(
            "{both} is listed in both compared and argument_only; a harness is in exactly one"
        )));
    }
    if let Some(neither) = declared_names.difference(&listed).next() {
        let package = str_of(member(declared, "package")?);
        let cbmc: Vec<String> = list(member(declared, "cbmc")?, "cbmc")?
            .iter()
            .map(|argument| str_of(argument).to_string())
            .collect();
        let run = format!(
            "{} --harness {neither} ... -Z unstable-options --export-json",
            super::stated_head(&package)
        );
        return Err(tool_failure(format!(
            "{neither} is in neither compared nor argument_only: run `bash scripts/rust-lane.sh \
             kani-compare {neither}`, which runs `{run} compare-without.json` and, where that \
             run's status is outside 125, 129, 130, 137 and 143, `{run} \
             compare-with.json --cbmc-args {}`, and has `bash scripts/tool.sh judge-kani compare` compare the two \
             runs; then list the harness in compared, or in argument_only only with the figures of a run \
             without the arguments that ran out of memory or time",
            cbmc.join(" ")
        )));
    }
    Ok(())
}

type Closures = (
    Vec<(String, Vec<(Value, Value)>)>,
    BTreeMap<String, Vec<String>>,
    BTreeMap<String, Vec<String>>,
);

/// `closures` checks each gap family's `closed_by` against the items the Verus declaration verifies
/// and the families with no gaps (`kani:FAMILY`), and its `trusts` against the trusted rows of the
/// inventory.
fn closures(top: &Path, families: &Object) -> Result<Closures, Error> {
    let verus = read_json(&top.join(VERUS))?;
    let verified: BTreeSet<String> = keys(member(&verus, "tests")?)?;
    let mut gapless = BTreeSet::new();
    for (family, spec) in families.iter() {
        if !crate::python::truthy(member(spec, "gaps")?) {
            gapless.insert(format!("kani:{family}"));
        }
    }
    let inventory = read_json(&top.join(INVENTORY))?;
    let mut trusted = BTreeSet::new();
    for row in list(member(&inventory, "rows")?, "rows")?.iter() {
        if crate::python::equal(member(row, "class")?, &Value::String(Text::from("trusted"))) {
            let item = string(member(row, "item")?, "an inventory item")?;
            trusted.insert(item.split(": ").next().unwrap_or_default().to_owned());
        }
    }
    let (mut gaps, mut closures, mut trusts) = (Vec::new(), BTreeMap::new(), BTreeMap::new());
    for (family, spec) in families.iter() {
        let declared_gaps = member(spec, "gaps")?;
        if !crate::python::truthy(declared_gaps) {
            continue;
        }
        let family = utf8(family)?;
        let empty = Value::Array(Vec::new());
        let items = strings(&list(
            lookup(spec, "closed_by")?.unwrap_or(&empty),
            "closed_by",
        )?)?;
        let trusting = strings(&list(lookup(spec, "trusts")?.unwrap_or(&empty), "trusts")?)?;
        let unverified: BTreeSet<&String> = items
            .iter()
            .filter(|item| !verified.contains(*item) && !gapless.contains(*item))
            .collect();
        if let Some(item) = unverified.first() {
            return Err(tool_failure(format!(
                "{family}'s gaps rest on {item}, which neither the Verus declaration verifies nor a \
                 gapless family proves"
            )));
        }
        let untrusted: BTreeSet<&String> = trusting
            .iter()
            .filter(|item| !trusted.contains(*item))
            .collect();
        if let Some(item) = untrusted.first() {
            return Err(tool_failure(format!(
                "{family}'s gaps trust {item}, which no trusted inventory row names"
            )));
        }
        let lengths = list(declared_gaps, "gaps")?
            .iter()
            .map(pair)
            .collect::<Result<Vec<_>, _>>()?;
        gaps.push((family.clone(), lengths));
        closures.insert(family.clone(), items);
        trusts.insert(family, trusting);
    }
    Ok((gaps, closures, trusts))
}

fn budgets(
    declared: &Value,
    profiles: &BTreeMap<String, Vec<String>>,
) -> Result<BTreeMap<String, Integer>, Error> {
    let names: Vec<&str> = profiles.keys().map(String::as_str).collect();
    let refused = || {
        tool_failure(format!(
            "the declaration's batch_budget must map each profile, {}, to its batch budget",
            names.join(", ")
        ))
    };
    let Some(Value::Object(counts)) = lookup(declared, "batch_budget")? else {
        return Err(refused());
    };
    let counts = sorted_members(counts)?;
    if counts
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        != names
    {
        return Err(refused());
    }
    let mut budgets = BTreeMap::new();
    for (name, size) in counts {
        let Some(budget) = positive(&size) else {
            return Err(tool_failure(format!(
                "the {name} profile's batch budget is {}; a batch budget is a positive count",
                repr(&size)
            )));
        };
        budgets.insert(name, budget);
    }
    Ok(budgets)
}

fn weights(
    declared: &Value,
    harnesses: &BTreeMap<String, Harness>,
    profiles: &BTreeMap<String, Vec<String>>,
    budgets: &BTreeMap<String, Integer>,
) -> Result<BTreeMap<String, Integer>, Error> {
    let weights = match lookup(declared, "weights")? {
        None => Object::new(),
        Some(Value::Object(weights)) => weights.clone(),
        Some(_) => {
            return Err(tool_failure(
                "the declaration's weights must map harness names to weights".to_owned(),
            ));
        }
    };
    let pr = &profiles["pr"];
    let mut kept = BTreeMap::new();
    for (name, weight) in sorted_members(&weights)? {
        if !harnesses.contains_key(&name) {
            return Err(tool_failure(format!(
                "the weight of {name} names no declared harness"
            )));
        }
        let Some(counted) = positive(&weight) else {
            return Err(tool_failure(format!(
                "the weight of {name} is {}; a weight is a positive count",
                repr(&weight)
            )));
        };
        let over = profiles.iter().find(|(profile, members)| {
            (pr.contains(&name) || members.contains(&name)) && counted > budgets[*profile]
        });
        if let Some((profile, _)) = over {
            return Err(tool_failure(format!(
                "the weight {counted} of {name} passes the {profile} profile's batch budget of {}",
                budgets[profile]
            )));
        }
        kept.insert(name, counted);
    }
    Ok(kept)
}

/// `profile_cases` gives the harnesses a run of `profile` judges, sorted: the `pr` harnesses, and for
/// another profile its own beside them. `profile` is `None` where the run names none.
///
/// # Errors
///
/// A tool failure `profile <repr> is not declared` for a profile outside the declaration.
pub fn profile_cases(expected: &Declaration, profile: Option<&str>) -> Result<Vec<String>, Error> {
    let Some(members) = profile.and_then(|profile| expected.profiles.get(profile)) else {
        let shown = profile.map_or_else(|| "None".to_owned(), |profile| Text::from(profile).repr());
        return Err(tool_failure(format!("profile {shown} is not declared")));
    };
    let cases: BTreeSet<&String> = expected.profiles["pr"].iter().chain(members).collect();
    Ok(cases.into_iter().cloned().collect())
}

/// `batches` cuts [`profile_cases`] in its order: a batch takes the next harnesses while their summed
/// weight stays within the profile's budget, and a harness that would pass it opens the next batch.
/// A harness weighs its declared weight, 1 where it declares none. A sum longer than an [`Integer`]
/// holds opens the next batch, since every budget is an [`Integer`].
///
/// # Errors
///
/// `batches` returns the error of [`profile_cases`] for a profile outside the declaration.
pub fn batches(expected: &Declaration, profile: Option<&str>) -> Result<Vec<Vec<String>>, Error> {
    let names = profile_cases(expected, profile)?;
    let budget = &expected.budgets[profile.expect("profile_cases accepted a named profile")];
    let one = Integer::from(1u64);
    let mut cut: Vec<Vec<String>> = Vec::new();
    let mut load = Integer::from(0u64);
    for name in names {
        let weight = expected.weights.get(&name).unwrap_or(&one);
        match Integer::sum([&load, weight]) {
            Some(summed) if !cut.is_empty() && summed <= *budget => load = summed,
            _ => {
                cut.push(Vec::new());
                load = weight.clone();
            }
        }
        cut.last_mut().expect("a batch is open").push(name);
    }
    Ok(cut)
}

/// `batch_files` names the files of each of `count` batches: `kani.KIND` for a profile of one
/// batch, `kani-N.KIND` for batch N of a profile of several.
pub fn batch_files(count: usize) -> Vec<BatchFiles> {
    let stems: Vec<String> = if count == 1 {
        vec!["kani".to_owned()]
    } else {
        (1..=count).map(|index| format!("kani-{index}")).collect()
    };
    stems
        .into_iter()
        .map(|stem| {
            let [argv, txt, exit] = KINDS.map(|kind| format!("{stem}.{kind}"));
            BatchFiles { argv, txt, exit }
        })
        .collect()
}

/// `evidence_files` gives the files a credited run of `profile` writes beside the common ones: the
/// run record, then each batch's files in batch order.
///
/// # Errors
///
/// `evidence_files` returns the error of [`profile_cases`] for a profile outside the declaration.
pub fn evidence_files(expected: &Declaration, profile: Option<&str>) -> Result<Vec<String>, Error> {
    let count = batches(expected, profile)?.len();
    let mut files = vec![RUN_RECORD.to_owned()];
    for batch in batch_files(count) {
        files.extend(batch.names().map(str::to_owned));
        files.push(batch_record(batch.stem()));
    }
    Ok(files)
}

/// `gap_assumptions` states each gap family as a receipt states it: the Verus items that close its
/// gaps, with the trusted rows they rest on, or `unproved` where its `closed_by` is empty.
pub fn gap_assumptions(expected: &Declaration) -> Vec<String> {
    let mut stated = Vec::new();
    for (family, gaps) in &expected.gaps {
        let lengths: Vec<String> = gaps
            .iter()
            .map(|(lo, hi)| format!("{}..{}", str_of(lo), str_of(hi)))
            .collect();
        let lengths = lengths.join(", ");
        let items = &expected.closures[family];
        let trusts = &expected.trusts[family];
        let trusting = if trusts.is_empty() {
            String::new()
        } else {
            format!("; trusts {}", trusts.join(", "))
        };
        stated.push(if items.is_empty() {
            format!("unproved: {family} at chunk lengths {lengths} units")
        } else {
            format!(
                "closed: {family} at chunk lengths {lengths} units rests on {}{trusting}",
                items.join(", ")
            )
        });
    }
    stated
}

/// `band_sources` starts every band file it renders with `BANDS_HEADER`.
pub const BANDS_HEADER: &str = concat!(
    "// Generated by `python3 scripts/judge-kani.py bands` from verification/kani/expected.json:\n",
    "// one Kani proof per declared band. Edit the declaration and regenerate.\n",
);

/// `band_file` names the file, relative to the checkout's top, from which the `verification` module
/// `module` of `crates/kestrike/src` includes its band proofs: `<source stem>_kani_bands.rs` beside
/// the module's source.
pub fn band_file(module: &str) -> PathBuf {
    let module = module.strip_suffix("::verification").unwrap_or(module);
    let source = Path::new("crates/kestrike/src").join(format!("{}.rs", module.replace("::", "/")));
    let stem = source
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    source.with_file_name(format!("{stem}_kani_bands.rs"))
}

/// `band_sources` renders each family's `bands!` invocation from the raw declaration `declared`,
/// keyed by the band file that holds it, in the order the families first name each file. A family's
/// harness `FAMILY_units_LO_HI` runs its `check` function over chunk lengths `LO..HI`.
///
/// # Errors
///
/// `band_sources` returns [`Error::Key`] when a family lacks `check`, `module` or `bands`,
/// [`Error::Type`] when a band is a number, a boolean or null, and [`Error::Value`] when a band
/// yields other than two members.
pub fn band_sources(declared: &Value) -> Result<Vec<(PathBuf, String)>, Error> {
    let mut files: Vec<(PathBuf, Vec<String>)> = Vec::new();
    for (family, spec) in object(member(declared, "families")?, "families")?.iter() {
        let mut lines = vec![
            "bands! {".to_owned(),
            format!("    {}:", str_of(member(spec, "check")?)),
        ];
        for band in list(member(spec, "bands")?, "bands")?.iter() {
            let (lo, hi) = pair(band)?;
            let (lo, hi) = (str_of(&lo), str_of(&hi));
            lines.push(format!("    {family}_units_{lo}_{hi} => ({lo}, {hi}),"));
        }
        let block = format!("{}\n}}\n", lines.join("\n"));
        let path = band_file(&str_of(member(spec, "module")?).to_string());
        match files.iter_mut().find(|(held, _)| *held == path) {
            Some((_, blocks)) => blocks.push(block),
            None => files.push((path, vec![block])),
        }
    }
    Ok(files
        .into_iter()
        .map(|(path, blocks)| (path, format!("{BANDS_HEADER}{}", blocks.join("\n"))))
        .collect())
}

fn object<'v>(value: &'v Value, what: &str) -> Result<&'v Object, Error> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(Error::Type(format!(
            "the declaration's {what} is no object"
        ))),
    }
}

fn list<'v>(value: &'v Value, what: &str) -> Result<std::borrow::Cow<'v, [Value]>, Error> {
    crate::python::iterated(value)
        .ok_or_else(|| Error::Type(format!("the declaration's {what} is not iterable")))
}

fn utf8(name: &Text) -> Result<String, Error> {
    name.to_str()
        .map(str::to_owned)
        .ok_or_else(|| Error::Value(format!("the name {} holds a lone surrogate", name.repr())))
}

/// `pair` unpacks the two members a Python iteration over `value` yields: an array's members, a
/// string's characters or an object's keys.
fn pair(value: &Value) -> Result<(Value, Value), Error> {
    let Some(members) = crate::python::iterated(value) else {
        return Err(Error::Type(format!(
            "the band {} is not iterable",
            repr(value)
        )));
    };
    match &*members {
        [lo, hi] => Ok((lo.clone(), hi.clone())),
        _ => Err(Error::Value(format!("the band {} is no pair", repr(value)))),
    }
}

fn positive(value: &Value) -> Option<Integer> {
    match value {
        Value::Integer(integer) if *integer >= Integer::from(1u64) => Some(integer.clone()),
        _ => None,
    }
}

fn sorted_members(object: &Object) -> Result<Vec<(String, Value)>, Error> {
    let mut members = object
        .iter()
        .map(|(name, value)| Ok((utf8(name)?, value.clone())))
        .collect::<Result<Vec<_>, Error>>()?;
    members.sort_by(|(left, _), (right, _)| left.cmp(right));
    Ok(members)
}

/// `keys` gives the UTF-8 strings among the members a Python iteration over `value` yields, the
/// only members a `closed_by` item can equal. It returns [`Error::Type`] for an array or object
/// member, which a Python set refuses as unhashable.
fn keys(value: &Value) -> Result<BTreeSet<String>, Error> {
    let mut names = BTreeSet::new();
    for member in list(value, "tests")?.iter() {
        match member {
            Value::String(name) => {
                if let Some(name) = name.to_str() {
                    names.insert(name.to_owned());
                }
            }
            Value::Array(_) => return Err(Error::Type("unhashable type: 'list'".to_owned())),
            Value::Object(_) => return Err(Error::Type("unhashable type: 'dict'".to_owned())),
            _ => {}
        }
    }
    Ok(names)
}

fn strings(values: &[Value]) -> Result<Vec<String>, Error> {
    values
        .iter()
        .map(|value| string(value, "a listed name").map(str::to_owned))
        .collect()
}

#[cfg(test)]
#[path = "declaration_tests.rs"]
mod tests;
