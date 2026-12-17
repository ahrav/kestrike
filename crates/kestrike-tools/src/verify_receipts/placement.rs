//! The place of a cited test: the crate and target whose sources resolve it. The declared
//! inventory lists tests for the required targets of its ordinary crates. A target with a
//! `catalog` member, a holder, lists its committed tests and behind them the tests the
//! declaration adds: the ones its job's records cite and no other target of its crate lists,
//! less the ones its target ignores. The declaration
//! refuses a holder whose committed list holds a test its own job cites, so a holder's test
//! that its job cites is an added one. [`Required`] reads the lists once for an admission and
//! tells the two kinds apart by the catalog, and [`Required::resolved`] places one cited test of
//! one job. A test that a record of the `workspace` job cites and that the committed list of a
//! target of another crate than that job's holder holds belongs to that target alone: two
//! committed lists that hold it leave it with no place, so no rule picks between them. A record
//! of every other job is answered by the holders that listed its test in the declaration that
//! no list of another crate changes: the lists as they stand with each such test back in the
//! `workspace` holder's. A test that no holder answers for, as one that the committed list of
//! a second target of the holder's own crate holds, belongs to the target whose committed list
//! holds it, for a record of every job. A record of
//! a lane that runs one crate's library, `miri` or `sweep`, is read from the library of the
//! crate the inventory's `miri` entry names, whatever holder lists its test and where none does.

use std::collections::{HashMap, HashSet};

use super::catalog::MIRI_SELECTIONS;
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
    /// every crate. A `tlc` or `quint` control is compared with its runner's outcome and a tag
    /// comparison control with its site's flags wherever its test is placed; a placed test of
    /// any job is still asked for its test function in the sources of its place.
    Unplaced,
    /// A holder, named here, answers for the test: it lists the test, or it is the `workspace`
    /// holder and the committed list of a target of another crate took the test from it. A
    /// holder whose target is its crate's library or a target of the library's sources resolves
    /// the test from each root of its crate, and a holder of an integration target from
    /// `tests/<target>.rs`.
    Holder(Place<'a>),
    /// A record of a lane that runs one crate's library, `miri` or `sweep`, cites the test:
    /// the library of the crate held here, the one the inventory's `miri` entry names and the
    /// lane's command runs, answers for the test function and for a control's text, whatever
    /// holder lists the test and where none does. `None` where the inventory names no such
    /// crate: the lane then has no library to read, and the citation is refused.
    Library(Option<&'a Text>),
    /// One committed list holds the test: of a target of another crate than the job's holder,
    /// or, where no holder answers for the test, of a target that is no holder, the holder's
    /// own crate's among them. The test is asked of that target's own source.
    Target(Place<'a>),
    /// Two committed lists hold the test, the first of them of a target of another crate than
    /// the job's holder or both of targets no holder answers for, so the test belongs to
    /// neither. The selector's declaration refuses
    /// such an inventory first; the admission refuses the citation where it is handed one.
    Shared(Place<'a>, Place<'a>),
}

/// The required lists of the inventory's ordinary crates, by the tests they hold.
#[derive(Default)]
pub(super) struct Required<'a> {
    /// Each test a committed list holds, with the targets that list it, in the inventory's
    /// order.
    listed: HashMap<Text, Vec<Place<'a>>>,
    /// Each test a holder answers for to a record of another job than [`WORKSPACE`], with those
    /// holders in the inventory's order: the tests of the holder's declared list, with each
    /// test that a list of another crate took from the `workspace` holder back in that
    /// holder's list and out of the list of a holder behind it that gained the test.
    held: HashMap<Text, Vec<Place<'a>>>,
    /// Each catalog job a holder names, with that holder.
    homes: HashMap<&'a Text, Place<'a>>,
    /// The crate whose library the lanes `miri` and `sweep` run, where the inventory's `miri`
    /// entry names one.
    lane: Option<&'a Text>,
}

/// A holder as [`Required::read`] finds it: its place, the tests its declared list holds, the
/// tests the records of its own job cite, whether that job is [`WORKSPACE`], and the tests its
/// target ignores.
struct Holder<'a, 'c> {
    place: Place<'a>,
    names: Vec<Text>,
    cited: Option<&'c HashSet<Text>>,
    ruled: bool,
    ignored: HashSet<&'a Text>,
}

/// The strings the crate's `ignored` map lists for `target`, and none where the map or the list
/// has another shape: the inventory's own check judges those shapes.
fn ignored<'a>(declaration: &'a Object, target: &Text) -> HashSet<&'a Text> {
    let Some(Value::Object(ignored)) = declaration.get("ignored") else {
        return HashSet::new();
    };
    let Some(Value::Array(names)) = ignored.get_text(target) else {
        return HashSet::new();
    };
    let strings = names.iter().filter_map(|name| match name {
        Value::String(name) => Some(name),
        _ => None,
    });
    strings.collect()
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
    /// shape rule takes, and a record that rule fails cites nothing.
    ///
    /// A record of another job than [`WORKSPACE`] is answered by the holders of a declaration
    /// that no list of another crate changes. There the `workspace` holder also lists each
    /// test its job cites that the committed list of a target of another crate holds, unless
    /// its own target ignores the test or a list of its own crate holds it first: a committed
    /// list of another target, or the list of a holder ahead of it. A holder of its crate
    /// behind it lists none of those tests that its own job cites: it gains such a test only
    /// where the `workspace` holder loses it.
    ///
    /// # Errors
    ///
    /// `read` returns a `TypeError` fault for an inventory that is no object and a `KeyError`
    /// fault for one without `ordinary`, an `AttributeError` fault for an `ordinary`, a crate, a
    /// `required` map or a target's witnesses that are no object, the faults of [`holder`], and
    /// a `ValueError` fault for a crate named `*` whose `required` map names a target: the
    /// source reader takes that name for every crate, and a place names one. A `required` map
    /// of that crate that names no target places nothing and is passed over.
    pub(super) fn read(
        inventory: &'a Value,
        catalog: &Value,
        fuzz: &[Text],
    ) -> Result<Self, Fault> {
        let cited = cited(catalog, fuzz);
        let mut lists = Self::default();
        let mut holders: Vec<Holder> = Vec::new();
        for (krate, declaration) in members(member(inventory, "ordinary")?)?.iter() {
            let declaration = members(declaration)?;
            let Some(required) = declaration.get("required") else {
                continue;
            };
            let required = members(required)?;
            if *krate == "*" && !required.is_empty() {
                let reason = "the ordinary crate '*' requires tests, and a required target's \
                              crate is one named directory";
                return Err(Fault::new("ValueError", reason));
            }
            for (target, witnesses) in required.iter() {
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
                let ignored = if ruled {
                    ignored(declaration, target)
                } else {
                    HashSet::new()
                };
                holders.push(Holder {
                    place,
                    names,
                    cited,
                    ruled,
                    ignored,
                });
            }
        }
        if let Value::Object(inventory) = inventory
            && let Some(Value::Object(miri)) = inventory.get("miri")
            && let Some(Value::String(krate)) = miri.get("crate")
        {
            lists.lane = Some(krate);
        }
        let taken = lists.taken(&holders);
        for (at, holder) in holders.iter().enumerate() {
            let krate = holder.place.krate;
            // A test this holder's job cites and that a `workspace` holder ahead of it in its
            // crate lost to another crate's list is one it gained by that loss alone.
            let gained = |name: &Text| {
                holder.cited.is_some_and(|cited| cited.contains(name))
                    && taken[..at]
                        .iter()
                        .zip(&holders)
                        .any(|(taken, ahead)| ahead.place.krate == krate && taken.contains(&name))
            };
            let kept = holder.names.iter().filter(|name| !gained(name));
            for name in kept.chain(taken[at].iter().copied()) {
                lists
                    .held
                    .entry(name.clone())
                    .or_default()
                    .push(holder.place);
            }
        }
        Ok(lists)
    }

    /// The tests each holder of `holders` lost to the committed list of a target of another
    /// crate: none for a holder of another job than [`WORKSPACE`], and for the `workspace`
    /// holder each test its job cites that such a list holds and that the declaration gives it
    /// where no such list does: one its own list lacks, its target does not ignore and no list
    /// of its own crate holds first, neither a committed list of another target nor the list of
    /// a holder ahead of it.
    fn taken<'h>(&self, holders: &'h [Holder<'a, '_>]) -> Vec<HashSet<&'h Text>> {
        let mut taken = Vec::with_capacity(holders.len());
        for (at, holder) in holders.iter().enumerate() {
            let krate = holder.place.krate;
            let lost = |test: &&Text| {
                let listed = self.listed.get(*test).map_or(&[][..], Vec::as_slice);
                let ahead = &holders[..at];
                listed.iter().any(|other| other.krate != krate)
                    && !listed.iter().any(|other| other.krate == krate)
                    && !holder.names.contains(*test)
                    && !holder.ignored.contains(test)
                    && !ahead
                        .iter()
                        .any(|ahead| ahead.place.krate == krate && ahead.names.contains(*test))
            };
            let cited = holder.cited.filter(|_| holder.ruled);
            taken.push(cited.into_iter().flatten().filter(lost).collect());
        }
        taken
    }

    /// `resolved` places `test` for a record of `job`. For the job [`WORKSPACE`], where the
    /// committed list of a target of another crate than the job's holder holds the test, the
    /// test belongs to that target if no second committed list holds it, and to no target if
    /// one does. Every other test, and each test of a record of another job, is placed by a
    /// holder that answers for it: the job's own holder, else the last such holder of that
    /// holder's crate, else the last such holder of the inventory. A test no holder answers
    /// for is placed by the committed lists that hold it: one list gives it to its target, two
    /// to neither, and none leaves it placed by no rule. A record of
    /// `miri` or `sweep` is placed by no holder: it reads the library of the crate those lanes
    /// run.
    pub(super) fn resolved(&self, test: &Text, job: &Text) -> Resolved<'a> {
        if MIRI_SELECTIONS.iter().any(|(lane, _)| *job == *lane) {
            return Resolved::Library(self.lane);
        }
        let listed = self.listed.get(test).map_or(&[][..], Vec::as_slice);
        let home = self.homes.get(job);
        let ruled = home.filter(|_| *job == WORKSPACE);
        let abroad =
            ruled.and_then(|home| listed.iter().position(|place| place.krate != home.krate));
        let Some(abroad) = abroad else {
            let holders = self.held.get(test).map_or(&[][..], Vec::as_slice);
            let last_of = |krate: &Text| holders.iter().rfind(|place| place.krate == krate);
            let own = home.and_then(|home| {
                let exact = holders.iter().find(|place| *place == home);
                exact.or_else(|| last_of(home.krate))
            });
            return match own.or(holders.last()) {
                Some(place) => Resolved::Holder(*place),
                // No holder answers: the committed list that holds the test places it.
                None => match listed {
                    [] => Resolved::Unplaced,
                    [place] => Resolved::Target(*place),
                    [first, second, ..] => Resolved::Shared(*first, *second),
                },
            };
        };
        match (0..listed.len()).find(|&at| at != abroad) {
            None => Resolved::Target(listed[abroad]),
            Some(second) => Resolved::Shared(listed[abroad], listed[second]),
        }
    }
}
