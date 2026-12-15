//! The place of a cited test: the crate and target whose sources resolve it. The declared
//! inventory lists tests for the required targets of its ordinary crates, and a target with a
//! `catalog` member, a holder, also lists the tests that its job's records cite and no other
//! target lists. [`Required`] reads those lists once for an admission, and
//! [`Required::resolved`] places one cited test of one job. A test that a target of another
//! crate than the job's holder lists belongs to that target alone: two targets that list it
//! leave it with no place, so no rule picks between them.

use std::collections::HashMap;

use super::fault::Fault;
use super::values::{key, member, members};
use crate::json::{Text, Value};
use crate::python;
use crate::text::text;

/// A required target that lists a test, with its crate. `holder` tells a target with a
/// `catalog` member.
#[derive(Clone, Copy)]
pub(super) struct Place<'a> {
    pub krate: &'a Text,
    pub target: &'a Text,
    holder: bool,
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
    /// One required target lists the test, a target of another crate than the job's holder.
    Target(Place<'a>),
    /// Two required targets list the test, the first of them in another crate than the job's
    /// holder, so the test belongs to neither. The selector's declaration refuses such an
    /// inventory first; the admission refuses the citation where it is handed one.
    Shared(Place<'a>, Place<'a>),
}

/// The required lists of the inventory's ordinary crates, by the tests they hold.
#[derive(Default)]
pub(super) struct Required<'a> {
    /// Each listed test with the targets that list it, in the inventory's order.
    listed: HashMap<Text, Vec<Place<'a>>>,
    /// Each catalog job a holder names, with the holder's crate.
    homes: HashMap<&'a Text, &'a Text>,
}

impl<'a> Required<'a> {
    /// `read` reads the `required` map of each crate under the inventory's `ordinary`. The list
    /// of a target that is no holder is read where it is a list, and its strings alone.
    ///
    /// # Errors
    ///
    /// `read` returns a `TypeError` fault for an inventory that is no object and a `KeyError`
    /// fault for one without `ordinary` or with a holder without `tests`, an `AttributeError`
    /// fault for an `ordinary`, a crate, a `required` map or a target's witnesses that are no
    /// object, and a `TypeError` fault for a test of a holder that Python cannot hash.
    pub(super) fn read(inventory: &'a Value) -> Result<Self, Fault> {
        let mut lists = Self::default();
        for (krate, declaration) in members(member(inventory, "ordinary")?)?.iter() {
            let Some(required) = members(declaration)?.get("required") else {
                continue;
            };
            for (target, witnesses) in members(required)?.iter() {
                let witnesses = members(witnesses)?;
                let job = witnesses.get("catalog");
                let place = Place {
                    krate,
                    target,
                    holder: job.is_some(),
                };
                let mut list = |name: &Text| {
                    let by = lists.listed.entry(name.clone()).or_default();
                    by.push(place);
                };
                match job {
                    None => {
                        if let Some(Value::Array(tests)) = witnesses.get("tests") {
                            for test in tests {
                                if let Value::String(name) = test {
                                    list(name);
                                }
                            }
                        }
                    }
                    Some(job) => {
                        if let Value::String(job) = job {
                            lists.homes.insert(job, krate);
                        }
                        let tests = witnesses
                            .get("tests")
                            .ok_or_else(|| Fault::new("KeyError", "'tests'"))?;
                        for name in python::iterated(tests).unwrap_or_default().iter() {
                            if let Value::String(name) = key(name)? {
                                list(name);
                            }
                        }
                    }
                }
            }
        }
        Ok(lists)
    }

    /// `resolved` places `test` for a record of `job`. Where a target of another crate than
    /// the job's holder lists the test, the test belongs to that target if no second required
    /// target lists it, and to no target if one does. Every other test is placed by the last
    /// holder that lists it, or by no rule. A job that no holder names has no other crate.
    pub(super) fn resolved(&self, test: &Text, job: &Text) -> Resolved<'a> {
        let listed = self.listed.get(test).map_or(&[][..], Vec::as_slice);
        let abroad = self
            .homes
            .get(job)
            .and_then(|home| listed.iter().position(|place| place.krate != *home));
        let Some(abroad) = abroad else {
            let holder = listed.iter().rev().find(|place| place.holder);
            return holder.map_or(Resolved::Unplaced, |place| Resolved::Holder(place.krate));
        };
        match (0..listed.len()).find(|&at| at != abroad) {
            None => Resolved::Target(listed[abroad]),
            Some(second) => Resolved::Shared(listed[abroad], listed[second]),
        }
    }
}
