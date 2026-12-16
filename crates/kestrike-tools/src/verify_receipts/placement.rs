//! The place of a cited test: the crate and target whose sources resolve it. The declared
//! inventory lists tests for the required targets of its ordinary crates. A target with a
//! `catalog` member, a holder, lists its committed tests and behind them the tests the
//! declaration adds: the ones its job's records cite and no other target lists. The declaration
//! refuses a holder whose committed list holds a test its own job cites, so a holder's test
//! that its job cites is an added one. [`Required`] reads the lists once for an admission and
//! tells the two kinds apart by the catalog, and [`Required::resolved`] places one cited test of
//! one job. A test that a record of the `workspace` job cites and that the committed list of a
//! target of another crate than that job's holder holds belongs to that target alone: two
//! committed lists that hold it leave it with no place, so no rule picks between them. A record
//! of every other job is judged where it was before the rule: in the target of a holder that
//! lists the test, or of the `workspace` holder where such a list took the test from it.

use std::collections::{HashMap, HashSet};

use super::fault::Fault;
use super::shapes::check_shape;
use super::values::{key, member, members};
use crate::json::{Object, Text, Value};
use crate::python;
use crate::selector::{WORKSPACE, cited_tests};
use crate::text::text;

/// A required target with its crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place<'a> {
    pub krate: &'a Text,
    pub target: &'a Text,
}

impl Place<'_> {
    pub(super) fn shown(&self) -> Text {
        text!(self.target, " of crate ", self.krate)
    }
}

/// Where a record of one job resolves a test it cites.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Resolved<'a> {
    /// No holder and no committed list places the test in a crate's sources. No test function
    /// is asked of it, and the text of a control whose job reads Rust source is searched in
    /// every crate. The controls of the other jobs read no source wherever their test is
    /// placed: a `tlc` or `quint` control is judged against its runner's outcome and a tag
    /// comparison control against its site's flags.
    Unplaced,
    /// A holder, named here, lists the test, or its job cites the test and the committed list of
    /// a target of another crate took it: the holder's target resolves it.
    Holder(Place<'a>),
    /// One committed list holds the test, of a target of another crate than the job's holder.
    Target(Place<'a>),
    /// Two committed lists hold the test, the first of them of a target of another crate than
    /// the job's holder, so the test belongs to neither. The selector's declaration refuses
    /// such an inventory first; the admission refuses the citation where it is handed one.
    Shared(Place<'a>, Place<'a>),
}

/// The required lists of the inventory's ordinary crates, by the tests they hold.
#[derive(Default)]
pub(super) struct Required<'a> {
    /// Each test a committed list holds, with the targets that list it, in the inventory's
    /// order.
    listed: HashMap<Text, Vec<Place<'a>>>,
    /// Each test a holder lists, committed or added, or that a holder's job cites and the
    /// committed list of a target of another crate holds, with those holders in the inventory's
    /// order.
    held: HashMap<Text, Vec<Place<'a>>>,
    /// Each catalog job a holder names, with that holder.
    homes: HashMap<&'a Text, Place<'a>>,
}

/// The tests each job's records of `catalog` cite, as the declaration reads them: a record the
/// shape rule fails under the fuzz lanes `fuzz` cites none, since the declaration takes no test
/// from it. A catalog that is no object, or whose `records` is no list, cites none here;
/// `records_of` and `keyed` of the records module say what the admission makes of those shapes.
fn cited<'c>(catalog: &'c Value, fuzz: &[Text]) -> HashMap<&'c Text, HashSet<Text>> {
    let mut cited: HashMap<&Text, HashSet<Text>> = HashMap::new();
    let Value::Object(catalog) = catalog else {
        return cited;
    };
    let Some(Value::Array(records)) = catalog.get("records") else {
        return cited;
    };
    for record in records {
        if let Value::Object(fields) = record
            && let Some(Value::String(job)) = fields.get("job")
            && check_shape(record, fuzz).is_none()
        {
            cited.entry(job).or_default().extend(cited_tests(record));
        }
    }
    cited
}

/// The strings of the `tests` of a target that is no holder, and none where they are no list.
fn plain(witnesses: &Object) -> Vec<Text> {
    let Some(Value::Array(tests)) = witnesses.get("tests") else {
        return Vec::new();
    };
    let strings = tests.iter().filter_map(|test| match test {
        Value::String(name) => Some(name.clone()),
        _ => None,
    });
    strings.collect()
}

/// The strings among the `tests` of a holder.
///
/// # Errors
///
/// `holder` returns a `KeyError` fault for witnesses without `tests` and a `TypeError` fault for
/// a test that Python cannot hash.
fn holder(witnesses: &Object) -> Result<Vec<Text>, Fault> {
    let tests = witnesses
        .get("tests")
        .ok_or_else(|| Fault::new("KeyError", "'tests'"))?;
    let mut names = Vec::new();
    for name in python::iterated(tests).unwrap_or_default().iter() {
        if let Value::String(name) = key(name)? {
            names.push(name.clone());
        }
    }
    Ok(names)
}

impl<'a> Required<'a> {
    /// `read` reads the `required` map of each crate under the inventory's `ordinary`. A
    /// holder's test that a record of its own job in `catalog` cites is one the declaration
    /// added, and every other test of a list is a committed one; `fuzz` names the lanes the
    /// shape rule takes, and a record that rule fails cites nothing. A test that the holder of
    /// the job [`WORKSPACE`] does not list, that its job cites and that the committed list of a
    /// target of another crate holds is one that list took from the holder: the holder still
    /// answers for it to a record of another job.
    ///
    /// # Errors
    ///
    /// `read` returns a `TypeError` fault for an inventory that is no object and a `KeyError`
    /// fault for one without `ordinary`, an `AttributeError` fault for an `ordinary`, a crate, a
    /// `required` map or a target's witnesses that are no object, the faults of [`holder`], and
    /// a `ValueError` fault for a crate named `*` that holds a `required` map: the source
    /// reader takes that name for every crate, and a place names one.
    pub(super) fn read(
        inventory: &'a Value,
        catalog: &Value,
        fuzz: &[Text],
    ) -> Result<Self, Fault> {
        let cited = cited(catalog, fuzz);
        let mut lists = Self::default();
        let mut holders = Vec::new();
        for (krate, declaration) in members(member(inventory, "ordinary")?)?.iter() {
            let Some(required) = members(declaration)?.get("required") else {
                continue;
            };
            if *krate == "*" {
                let reason = "the ordinary crate '*' requires tests, and a required target's \
                              crate is one named directory";
                return Err(Fault::new("ValueError", reason));
            }
            for (target, witnesses) in members(required)?.iter() {
                let witnesses = members(witnesses)?;
                let place = Place { krate, target };
                let Some(job) = witnesses.get("catalog") else {
                    for name in plain(witnesses) {
                        lists.listed.entry(name).or_default().push(place);
                    }
                    continue;
                };
                let (cited, ruled) = match job {
                    Value::String(job) => {
                        lists.homes.insert(job, place);
                        (cited.get(job), *job == WORKSPACE)
                    }
                    _ => (None, false),
                };
                let names = holder(witnesses)?;
                for name in &names {
                    if !cited.is_some_and(|cited| cited.contains(name)) {
                        lists.listed.entry(name.clone()).or_default().push(place);
                    }
                }
                holders.push((place, names, cited.filter(|_| ruled)));
            }
        }
        for (place, names, cited) in holders {
            let elsewhere = |test: &&Text| {
                let listed = lists.listed.get(*test);
                listed.is_some_and(|listed| listed.iter().any(|other| other.krate != place.krate))
            };
            let taken: Vec<&Text> = cited
                .into_iter()
                .flatten()
                .filter(elsewhere)
                .filter(|test| !names.contains(test))
                .collect();
            for name in names.iter().chain(taken) {
                lists.held.entry(name.clone()).or_default().push(place);
            }
        }
        Ok(lists)
    }

    /// `resolved` places `test` for a record of `job`. For the job [`WORKSPACE`], where the
    /// committed list of a target of another crate than the job's holder holds the test, the
    /// test belongs to that target if no second committed list holds it, and to no target if
    /// one does. Every other test, and each test of a record of another job, is placed by a
    /// holder that answers for it: the job's own holder, else the last such holder of that
    /// holder's crate, else the last such holder of the inventory; or by no rule.
    pub(super) fn resolved(&self, test: &Text, job: &Text) -> Resolved<'a> {
        let listed = self.listed.get(test).map_or(&[][..], Vec::as_slice);
        let home = self.homes.get(job);
        let ruled = home.filter(|_| *job == WORKSPACE);
        let abroad =
            ruled.and_then(|home| listed.iter().position(|place| place.krate != home.krate));
        let Some(abroad) = abroad else {
            let holders = self.held.get(test).map_or(&[][..], Vec::as_slice);
            let own = home.and_then(|home| {
                let exact = holders.iter().find(|place| *place == home);
                exact.or_else(|| holders.iter().rfind(|place| place.krate == home.krate))
            });
            let holder = own.or(holders.last());
            return holder.map_or(Resolved::Unplaced, |place| Resolved::Holder(*place));
        };
        match (0..listed.len()).find(|&at| at != abroad) {
            None => Resolved::Target(listed[abroad]),
            Some(second) => Resolved::Shared(listed[abroad], listed[second]),
        }
    }
}
