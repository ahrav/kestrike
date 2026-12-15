//! The place of a cited test: the crate and target whose sources resolve it. The declared
//! inventory lists tests for the required targets of its ordinary crates. A target with a
//! `catalog` member, a holder, lists its committed tests and behind them the tests the
//! declaration adds: the ones its job's records cite and no other target lists. The declaration
//! refuses a holder whose committed list holds a test its own job cites, so a holder's test
//! that its job cites is an added one. [`Required`] reads the lists once for an admission and
//! tells the two kinds apart by the catalog, and [`Required::resolved`] places one cited test of
//! one job. A test that the committed list of a target of another crate than the job's holder
//! holds belongs to that target alone: two committed lists that hold it leave it with no place,
//! so no rule picks between them.

use std::collections::{HashMap, HashSet};

use super::fault::Fault;
use super::values::{key, member, members};
use crate::json::{Object, Text, Value};
use crate::python;
use crate::selector::cited_tests;
use crate::text::text;

/// A required target whose committed list holds a test, with its crate.
#[derive(Clone, Copy)]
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
pub(super) enum Resolved<'a> {
    /// No rule places the test: its control's text is searched in every crate, and no test
    /// function is asked of it.
    Unplaced,
    /// A holder lists the test, and the roots of the holder's crate, named here, resolve it.
    Holder(&'a Text),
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
    /// Each test a holder lists, committed or added, with the crates of the holders that list
    /// it, in the inventory's order.
    held: HashMap<Text, Vec<&'a Text>>,
    /// Each catalog job a holder names, with the holder's crate.
    homes: HashMap<&'a Text, &'a Text>,
}

/// The tests each job's records of `catalog` cite. A catalog of another shape than a map with a
/// list of records cites none here, and the admission reports it. A record the shape rule fails
/// counts though the declaration takes no test from it: the admission refuses that record.
fn cited(catalog: &Value) -> HashMap<&Text, HashSet<Text>> {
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
    /// added, and every other test of a list is a committed one.
    ///
    /// # Errors
    ///
    /// `read` returns a `TypeError` fault for an inventory that is no object and a `KeyError`
    /// fault for one without `ordinary`, an `AttributeError` fault for an `ordinary`, a crate, a
    /// `required` map or a target's witnesses that are no object, and the faults of [`holder`].
    pub(super) fn read(inventory: &'a Value, catalog: &Value) -> Result<Self, Fault> {
        let cited = cited(catalog);
        let mut lists = Self::default();
        for (krate, declaration) in members(member(inventory, "ordinary")?)?.iter() {
            let Some(required) = members(declaration)?.get("required") else {
                continue;
            };
            for (target, witnesses) in members(required)?.iter() {
                let witnesses = members(witnesses)?;
                let place = Place { krate, target };
                let Some(job) = witnesses.get("catalog") else {
                    for name in plain(witnesses) {
                        lists.listed.entry(name).or_default().push(place);
                    }
                    continue;
                };
                let added = match job {
                    Value::String(job) => {
                        lists.homes.insert(job, krate);
                        cited.get(job)
                    }
                    _ => None,
                };
                for name in holder(witnesses)? {
                    lists.held.entry(name.clone()).or_default().push(krate);
                    if !added.is_some_and(|added| added.contains(&name)) {
                        lists.listed.entry(name).or_default().push(place);
                    }
                }
            }
        }
        Ok(lists)
    }

    /// `resolved` places `test` for a record of `job`. Where the committed list of a target of
    /// another crate than the job's holder holds the test, the test belongs to that target if
    /// no second committed list holds it, and to no target if one does. Every other test is
    /// placed by the job's holder where its crate holds a holder that lists the test, else by
    /// the last holder that lists it, or by no rule. A job that no holder names has no other
    /// crate.
    pub(super) fn resolved(&self, test: &Text, job: &Text) -> Resolved<'a> {
        let listed = self.listed.get(test).map_or(&[][..], Vec::as_slice);
        let home = self.homes.get(job);
        let abroad = home.and_then(|home| listed.iter().position(|place| place.krate != *home));
        let Some(abroad) = abroad else {
            let holders = self.held.get(test).map_or(&[][..], Vec::as_slice);
            let own = home.filter(|home| holders.contains(home));
            let holder = own.or(holders.last());
            return holder.map_or(Resolved::Unplaced, |krate| Resolved::Holder(krate));
        };
        match (0..listed.len()).find(|&at| at != abroad) {
            None => Resolved::Target(listed[abroad]),
            Some(second) => Resolved::Shared(listed[abroad], listed[second]),
        }
    }
}
