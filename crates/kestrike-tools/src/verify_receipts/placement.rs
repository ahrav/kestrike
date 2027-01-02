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
//! holds it, for a record of every job that has no entry of its own. A lane with an entry of
//! its own is placed by that entry ahead of every holder and every committed list, since the
//! entry says where the lane's command runs: a holder or a list of any crate that holds the
//! same id answers for no record of such a lane. A record of
//! a lane that runs one crate's library, `miri` or `sweep`, is read from the library its
//! lane's command runs, whatever holder lists its test and where none does: the library of
//! the one crate that command names, and an inventory whose `miri` entry names another crate
//! is refused. The `qemu` lane's command runs that same library, and its entry places a test
//! there or is refused. A record of the `loom` lane is placed by its own module's list, in the
//! library of the one ordinary crate that declares the module's target. The entry of a
//! qualified lane names a crate and a target, and a list of the `asan` entry places a test in
//! its target, in the one ordinary crate that declares
//! that target. A cited case of a checker's job is no test function of a Rust target: the
//! checker's declaration lists it. A test that none of these places has no source to be read
//! from, and the admission refuses its citation.

use std::collections::{HashMap, HashSet};

use super::catalog::MIRI_SELECTIONS;
use super::checker::Checker;
use super::fault::Fault;
use super::rooting::names_library;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Resolved<'a> {
    /// No holder, no committed list and no entry of the citing lane places the test in a
    /// crate's sources: no source answers for it, and the admission refuses the citation. No
    /// function is searched for among the crates in its place.
    Unplaced,
    /// The citing job is a checker's, and no holder and no committed list places the cited
    /// name: it is a case of the checker's declaration, which lists it, and no test function
    /// of a Rust target. A `tlc` or `quint` control is compared with its runner's outcome and a
    /// tag comparison control with its site's flags; a `kani` control is read from the library
    /// of the package the checker's declaration names.
    Case,
    /// The entry of the citing lane places the test: the crate and target that a qualified
    /// lane's entry names, or the target whose list of the `asan` entry holds the test, in
    /// the one ordinary crate that declares that target. The test is asked of that target's
    /// own source, ahead of every holder and every committed list.
    Lane(Place<'a>),
    /// A holder, named here, answers for the test: it lists the test, or it is the `workspace`
    /// holder and the committed list of a target of another crate took the test from it. A
    /// holder resolves the test from the one root of its target: for a holder at its crate's
    /// library, the library file that the crate's manifest selects.
    Holder(Place<'a>),
    /// A record of a lane that runs one crate's library cites the test: `miri`, `sweep` or
    /// `qemu`, whose command runs the library of one fixed crate, or `loom`, whose command
    /// runs the library of the crate that declares its module's target. The library of the
    /// crate held here answers for the test function and for a control's text, whatever
    /// holder lists the test and where none does. `None` where the inventory's `miri` entry
    /// names no crate: the lane then has no library to read, and the citation is refused.
    Library(Option<&'a Text>),
    /// The citing lane's command runs the library of one fixed crate, and the lane's entry
    /// in the inventory names the crate held here, another one: no source of that crate
    /// answers for the lane, and the citation is refused.
    Foreign(&'a Text),
    /// The citing lane's command runs one crate's library, and the lane's entry names the
    /// target held here, which is no library of its crate: the command never builds it, and
    /// the citation is refused.
    NoLibrary(Place<'a>),
    /// One committed list holds the test: of a target of another crate than the job's holder,
    /// or, where no holder answers for the test, of a target that is no holder, the holder's
    /// own crate's among them. The test is asked of that target's own source.
    Target(Place<'a>),
    /// Two committed lists hold the test, the first of them of a target of another crate than
    /// the job's holder or both of targets no holder answers for, so the test belongs to
    /// neither; or two lists of the citing lane's entry hold it for two targets. The selector's
    /// declaration refuses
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
    /// The crate whose library the commands of the lanes `miri`, `sweep` and `qemu` run.
    command: &'a str,
    /// The crate that the inventory's `miri` entry names for the lanes `miri` and `sweep`.
    lane: Option<&'a Text>,
    /// The lanes with an entry of their own, which says where their command runs: each
    /// qualified lane, `qemu`, `loom` and `asan`.
    entries: HashSet<&'a str>,
    /// The crate and target that the entry of a lane names for every test of the lane: each
    /// qualified lane whose entry holds a `crate` and a `target`, and `qemu`.
    lanes: HashMap<&'a str, Place<'a>>,
    /// Each test that a list of the `asan` entry holds, with the targets whose lists hold it,
    /// each in the one ordinary crate that declares it.
    tested: HashMap<&'a Text, Vec<Place<'a>>>,
    /// Each test that the list of a `loom` module holds, by the module and then by the test,
    /// with the module's target in the one ordinary crate that declares it.
    modelled: HashMap<&'a Text, HashMap<&'a Text, Place<'a>>>,
}

/// The lanes whose entry lists its tests target by target, with where each list stands: the
/// modules of `loom`, each with a `target`, and the targets under `required` of `asan`.
const LISTED_LANES: [&str; 2] = ["loom", "asan"];

/// The lane whose entry names one crate and target, and whose command runs the library of
/// the crate [`LIBRARY_CRATE`].
pub(super) const QEMU: &str = "qemu";

/// The crate whose library the commands of the lanes `miri`, `sweep` and `qemu` run: the lane
/// script gives each of them `-p kestrike --lib`, whatever crate an entry of the inventory
/// names. A case holds this name to the script's commands.
pub(super) const LIBRARY_CRATE: &str = "kestrike";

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
    /// source reader refuses that name, and a place names one crate directory. A `required` map
    /// of that crate that names no target places nothing and is passed over.
    ///
    /// `command` is the crate whose library the commands of the lanes `miri`, `sweep` and
    /// `qemu` run: [`LIBRARY_CRATE`] for a checkout of this repository.
    pub(super) fn read(
        inventory: &'a Value,
        catalog: &Value,
        fuzz: &[Text],
        command: &'a str,
    ) -> Result<Self, Fault> {
        let cited = cited(catalog, fuzz);
        let mut lists = Self {
            command,
            ..Self::default()
        };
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
        lists.lane_entries(inventory);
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

    /// `lane_entries` reads where the entries of the lanes place their own tests, and which
    /// lanes have an entry. The entry of a qualified lane, and the `qemu` entry, that holds
    /// a `crate` and a `target` names them for each of its tests. Each module of `loom`
    /// names a `target` beside its `tests`, and each member of `required` of `asan` is a
    /// target with its `tests`: such a target stands in the one ordinary crate whose
    /// `targets` name it, and a target that no crate or more than one declares places
    /// nothing. A `loom` module's tests are kept by the module, so that one name in two
    /// modules is each module's own. An entry of another shape places nothing: the
    /// inventory's own check judges those shapes.
    fn lane_entries(&mut self, inventory: &'a Value) {
        let Value::Object(inventory) = inventory else {
            return;
        };
        let place = |entry: &'a Value| -> Option<Place<'a>> {
            let Value::Object(entry) = entry else {
                return None;
            };
            match (entry.get("crate"), entry.get("target")) {
                (Some(Value::String(krate)), Some(Value::String(target))) => {
                    Some(Place { krate, target })
                }
                _ => None,
            }
        };
        if let Some(Value::Object(qualified)) = inventory.get("qualified") {
            for (lane, entry) in qualified.iter() {
                let Some(lane) = lane.to_str() else {
                    continue;
                };
                self.entries.insert(lane);
                if let Some(place) = place(entry) {
                    self.lanes.insert(lane, place);
                }
            }
        }
        if let Some(entry) = inventory.get(QEMU) {
            self.entries.insert(QEMU);
            if let Some(place) = place(entry) {
                self.lanes.insert(QEMU, place);
            }
        }
        let mut owners: HashMap<&'a Text, Vec<&'a Text>> = HashMap::new();
        if let Some(Value::Object(ordinary)) = inventory.get("ordinary") {
            for (krate, declaration) in ordinary.iter() {
                let Value::Object(declaration) = declaration else {
                    continue;
                };
                let Some(Value::Array(targets)) = declaration.get("targets") else {
                    continue;
                };
                for target in targets {
                    if let Value::String(target) = target {
                        owners.entry(target).or_default().push(krate);
                    }
                }
            }
        }
        let owned = |target: &'a Text| -> Option<Place<'a>> {
            let [krate] = owners.get(target).map(Vec::as_slice)? else {
                return None;
            };
            Some(Place { krate, target })
        };
        let listed = |tests: Option<&'a Value>| {
            let tests = match tests {
                Some(Value::Array(tests)) => &tests[..],
                _ => &[],
            };
            tests.iter().filter_map(|test| match test {
                Value::String(test) => Some(test),
                _ => None,
            })
        };
        if let Some(Value::Object(loom)) = inventory.get(LISTED_LANES[0]) {
            self.entries.insert(LISTED_LANES[0]);
            for (module, declared) in loom.iter() {
                if let Value::Object(declared) = declared
                    && let Some(Value::String(target)) = declared.get("target")
                    && let Some(place) = owned(target)
                {
                    for test in listed(declared.get("tests")) {
                        self.modelled.entry(module).or_default().insert(test, place);
                    }
                }
            }
        }
        if let Some(Value::Object(asan)) = inventory.get(LISTED_LANES[1]) {
            self.entries.insert(LISTED_LANES[1]);
            if let Some(Value::Object(required)) = asan.get("required") {
                for (target, witnesses) in required.iter() {
                    if let Value::Object(witnesses) = witnesses
                        && let Some(place) = owned(target)
                    {
                        for test in listed(witnesses.get("tests")) {
                            let places = self.tested.entry(test).or_default();
                            if !places.contains(&place) {
                                places.push(place);
                            }
                        }
                    }
                }
            }
        }
    }

    /// `by_entry` places `test` for a record of the lane `lane`, which has an entry of its
    /// own, with the record's `module`. The entry says where the lane's command runs, so it
    /// answers ahead of every holder and every committed list, and no list of another crate
    /// or of another target that holds the same id answers in its place. The `qemu` lane's
    /// command runs the library of the one crate `command`: an entry that names another
    /// crate is [`Resolved::Foreign`], and one that names another target of that crate than
    /// its library is [`Resolved::NoLibrary`]. A `loom` record is placed by the list of its
    /// own module, in the library of the crate that declares the module's target, and a
    /// module whose target is no library of that crate is [`Resolved::NoLibrary`]. A
    /// qualified lane is placed in the crate and target its entry names, and an `asan` record
    /// in the one target whose list of the entry holds the test, or in neither of two. An
    /// entry that places no such test leaves it unplaced.
    fn by_entry(&self, test: &Text, lane: &str, module: Option<&Text>) -> Resolved<'a> {
        let library = |place: Place<'a>| {
            let named = (place.krate.to_str(), place.target.to_str());
            match named {
                (Some(krate), Some(target)) if names_library(krate, target) => {
                    Resolved::Library(Some(place.krate))
                }
                _ => Resolved::NoLibrary(place),
            }
        };
        if lane == QEMU {
            return match self.lanes.get(QEMU) {
                None => Resolved::Unplaced,
                Some(place) if *place.krate != self.command => Resolved::Foreign(place.krate),
                Some(place) => library(*place),
            };
        }
        if lane == LISTED_LANES[0] {
            let tests = module.and_then(|module| self.modelled.get(module));
            let place = tests.and_then(|tests| tests.get(test));
            return place.map_or(Resolved::Unplaced, |place| library(*place));
        }
        if let Some(place) = self.lanes.get(lane) {
            return Resolved::Lane(*place);
        }
        match self.tested.get(test).map_or(&[][..], Vec::as_slice) {
            [place] if lane == LISTED_LANES[1] => Resolved::Lane(*place),
            [first, second, ..] if lane == LISTED_LANES[1] => Resolved::Shared(*first, *second),
            _ => Resolved::Unplaced,
        }
    }

    /// `resolved` places `test` for a record of `job` whose module is `module`. A record of
    /// `miri` or `sweep` is placed by no holder: it reads the library of the crate those
    /// lanes' command runs, and an inventory whose `miri` entry names another crate than
    /// that one is [`Resolved::Foreign`]. A record of a lane with an entry of its own is
    /// placed by [`Self::by_entry`], ahead of every holder and committed list. For the job
    /// [`WORKSPACE`], where the
    /// committed list of a target of another crate than the job's holder holds the test, the
    /// test belongs to that target if no second committed list holds it, and to no target if
    /// one does. Every other test, and each test of a record of another job, is placed by a
    /// holder that answers for it: the job's own holder, else the last such holder of that
    /// holder's crate, else the last such holder of the inventory. A test no holder answers
    /// for is placed by the committed lists that hold it: one list gives it to its target, two
    /// to neither, and none leaves it to the checker's declaration for a checker's job, and
    /// unplaced for every other.
    pub(super) fn resolved(&self, test: &Text, job: &Text, module: Option<&Text>) -> Resolved<'a> {
        let word = job.to_str().unwrap_or_default();
        if MIRI_SELECTIONS.iter().any(|(lane, _)| *job == *lane) {
            return match self.lane {
                Some(krate) if *krate != self.command => Resolved::Foreign(krate),
                lane => Resolved::Library(lane),
            };
        }
        if self.entries.contains(word) {
            return self.by_entry(test, word, module);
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
                    [] if Checker::of(word).is_some() => Resolved::Case,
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

#[cfg(test)]
#[path = "placement_tests.rs"]
mod tests;
