//! The lanes an event selects, each with the domain a complete receipt covers: the exact names
//! the lane executes, or any nonzero execution count, and the exact execution count where the
//! inventory declares one. [`lane_domains`] reads the inventory and each checker's committed
//! declaration below the checkout, so receipt checks use the committed domain.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::checker::{Checker, TAG_COMPARE};
use super::fault::Fault;
use super::policy::{EVENT_HEAVY, HEAVY_JOBS, selected_jobs};
use super::receipt::declared_lanes;
use super::shared::read_json;
use super::values::member;
use crate::genmc;
use crate::json::{Integer, Text, Value};
use crate::{python, selector};

/// The lanes every event selects.
const FAST_LANES: [&str; 5] = ["workspace", "rc11", "campaigns", "search", "fuzz-smoke"];

/// The barrier lane's declaration, as a path below the checkout.
pub(super) const BARRIERS: &str = "verification/barriers/expected.json";

/// A lane's job and its module: a Loom module, a checker profile, or `None`.
pub type LaneKey = (Text, Option<Text>);

/// What a complete receipt of one lane covers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Domain {
    /// The exact names the lane executes, or `None` where any nonzero execution count completes
    /// the lane.
    pub names: Option<BTreeSet<Text>>,
    /// The exact execution count, where the inventory declares one.
    pub count: Option<Integer>,
}

/// `names_of` returns the members Python's iteration gives `value` as a set of texts: an array's
/// items or an object's names.
fn names_of(value: &Value, what: &str) -> Result<BTreeSet<Text>, Fault> {
    let items = python::iterated(value).ok_or_else(|| {
        Fault::new(
            "TypeError",
            format!("'{}' object is not iterable", python::type_name(value)),
        )
    })?;
    items
        .iter()
        .map(|item| match item {
            Value::String(name) => Ok(name.clone()),
            other => Err(Fault::new(
                "TypeError",
                format!("{what} hold a {}, no text", python::type_name(other)),
            )),
        })
        .collect()
}

fn named(value: &Value, what: &str) -> Result<Domain, Fault> {
    Ok(Domain {
        names: Some(names_of(value, what)?),
        count: None,
    })
}

/// `counted` is the domain of `tests` run `times` times each: the tests as names and the count
/// of the list's items, repeated ones included, times `times`.
fn counted(tests: &[Text], times: &Integer) -> Result<Domain, Fault> {
    let count = Integer::sum(tests.iter().map(|_| times))
        .ok_or_else(|| Fault::new("MemoryError", "the lane's declared execution count"))?;
    Ok(Domain {
        names: Some(tests.iter().cloned().collect()),
        count: Some(count),
    })
}

fn texts(value: &Value, what: &str) -> Result<Vec<Text>, Fault> {
    let Value::Array(items) = value else {
        return Err(Fault::new(
            "TypeError",
            format!("{what} are a {}, no list", python::type_name(value)),
        ));
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(name) => Ok(name.clone()),
            other => Err(Fault::new(
                "TypeError",
                format!("{what} hold a {}, no text", python::type_name(other)),
            )),
        })
        .collect()
}

fn selector_fault(error: selector::Error) -> Fault {
    match error {
        selector::Error::Refused(refusal) => Fault::new("Refusal", refusal.reason().clone()),
        selector::Error::Fault(words) => Fault::new("ValueError", words),
    }
}

fn genmc_fault(error: &genmc::refusal::Error) -> Fault {
    use genmc::refusal::Error;
    let class = match error {
        Error::Refusal(_) => "Crash",
        Error::Os(_) => "OSError",
        Error::Value(_) => "ValueError",
        Error::Key(_) => "KeyError",
        Error::Type(_) => "TypeError",
        Error::Runtime(_) | Error::Loop(_) => "RuntimeError",
        Error::Index(_) => "IndexError",
    };
    Fault::new(class, error.to_string())
}

/// `lane_domains` returns each lane `event` selects with its [`Domain`], keyed by job and
/// module. `committed` is the value of the committed inventory file, whose `qualified` lanes
/// with a target are the qualified test lanes, and `declared` is the inventory the selector
/// loads from it.
///
/// Every event selects [`FAST_LANES`], the RC11 lane with its declared tests as names, the
/// barrier lane with its declared sites as names where the policy selects that job, and each
/// selected qualified test lane with its selection as names and count. A heavy event also
/// selects the Miri lane and the seed sweep, each Loom module less its ignored tests, the GenMC
/// profile's cases, the Quint tests less the blocked ones, the QEMU lane, each heavy tag
/// comparison lane, and the `fuzz`, `verus`, `asan`, `kani` and `tlc` lanes with any nonzero
/// count. The profile is `scheduled` for the `schedule` event and `pr` for every other.
///
/// # Errors
///
/// `lane_domains` returns a `KeyError` fault for an `event` outside the policy, the crash of
/// [`read_json`] for a declaration, and a fault where the inventory or a declaration lacks a
/// member a rule reads, holds one of another type, or names a test that is no text.
pub fn lane_domains(
    event: &str,
    top: &Path,
    committed: &Value,
    declared: &Value,
) -> Result<BTreeMap<LaneKey, Domain>, Fault> {
    let Some(&(_, heavy)) = EVENT_HEAVY.iter().find(|(name, _)| *name == event) else {
        return Err(Fault::new("KeyError", Text::from(event).repr()));
    };
    let key = |job: &str, module: Option<&str>| (Text::from(job), module.map(Text::from));
    let declaration = |job: &str| {
        let checker = Checker::of(job).expect("a checker job");
        read_json(&top.join(checker.declaration()))
    };
    let mut domains = BTreeMap::new();
    for job in FAST_LANES {
        domains.insert(key(job, None), Domain::default());
    }
    let rc11 = declaration("rc11")?;
    domains.insert(
        key("rc11", None),
        named(member(&rc11, "tests")?, "the rc11 tests")?,
    );
    let selected: Vec<&str> = selected_jobs(heavy).collect();
    if selected.contains(&"barriers") {
        let barriers = read_json(&top.join(BARRIERS))?;
        let mut sites = Vec::new();
        for site in python::iterated(member(&barriers, "sites")?)
            .unwrap_or_default()
            .iter()
        {
            sites.push(member(site, "site")?.clone());
        }
        let sites = Value::Array(sites);
        domains.insert(key("barriers", None), named(&sites, "the barrier sites")?);
    }
    for lane in declared_lanes(committed, true)? {
        if lane.to_str().is_some_and(|lane| selected.contains(&lane)) {
            let declared = member(declared, "qualified")?;
            let declared = match declared {
                Value::Object(lanes) => lanes.get_text(lane),
                _ => None,
            }
            .ok_or_else(|| Fault::new("KeyError", lane.repr()))?;
            let tests = selector::selection_of(declared).map_err(selector_fault)?;
            let domain = counted(&tests, &Integer::from(1u64))?;
            domains.insert((lane.clone(), None), domain);
        }
    }
    if !heavy {
        return Ok(domains);
    }
    let sweep = member(declared, "miri_sweep")?;
    let miri = member(member(declared, "miri")?, "tests")?;
    domains.insert(key("miri", None), named(miri, "the miri tests")?);
    let tests = texts(member(sweep, "tests")?, "the sweep's tests")?;
    let Value::Integer(seeds) = member(sweep, "seeds")? else {
        return Err(Fault::new("TypeError", "the sweep's seeds are no integer"));
    };
    domains.insert(key("sweep", None), counted(&tests, seeds)?);
    let Value::Object(loom) = member(declared, "loom")? else {
        return Err(Fault::new(
            "AttributeError",
            "the inventory's loom modules are no object",
        ));
    };
    for (module, declared) in loom.iter() {
        let mut names = names_of(member(declared, "tests")?, "a loom module's tests")?;
        for ignored in names_of(member(declared, "ignored")?, "a loom module's ignores")? {
            names.remove(&ignored);
        }
        let domain = Domain {
            names: Some(names),
            count: None,
        };
        domains.insert((Text::from("loom"), Some(module.clone())), domain);
    }
    let profile = if event == "schedule" {
        "scheduled"
    } else {
        "pr"
    };
    let cases =
        genmc::profile::profile_cases(&declaration("genmc")?, &Value::String(Text::from(profile)))
            .map_err(|error| genmc_fault(&error))?;
    let cases = named(&Value::Array(cases), "the genmc cases")?;
    domains.insert(key("genmc", Some(profile)), cases);
    for job in ["fuzz", "verus", "asan"] {
        domains.insert(key(job, None), Domain::default());
    }
    let quint = declaration("quint")?;
    let mut tests = names_of(member(&quint, "tests")?, "the quint tests")?;
    if let Value::Object(quint) = &quint
        && let Some(blocked) = quint.get("blocked")
    {
        for blocked in names_of(blocked, "the blocked quint tests")? {
            tests.remove(&blocked);
        }
    }
    let quint = Domain {
        names: Some(tests),
        count: None,
    };
    domains.insert(key("quint", None), quint);
    if HEAVY_JOBS.contains(&"qemu") {
        let tests = texts(
            member(member(declared, "qemu")?, "tests")?,
            "the qemu tests",
        )?;
        domains.insert(key("qemu", None), counted(&tests, &Integer::from(1u64))?);
    }
    for job in TAG_COMPARE {
        if HEAVY_JOBS.contains(&job) {
            let tests = declaration(job)?;
            let domain = named(member(&tests, "tests")?, "the tag comparison tests")?;
            domains.insert(key(job, None), domain);
        }
    }
    for job in ["kani", "tlc"] {
        domains.insert(key(job, Some(profile)), Domain::default());
    }
    Ok(domains)
}

#[cfg(test)]
#[path = "domains_tests.rs"]
mod tests;
