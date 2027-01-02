//! [`LaneJudge`] checks libtest listings against the registry and inventory. Its listings are the
//! ones the lane's readers compile from each target's root for a lane architecture. The caller
//! supplies the inventory, registry, and day used to evaluate quarantine rows.

use std::path::Path;

use super::fault::Fault;
use super::lane::{Arch, LaneRoot};
use super::rooting::{Kind, Rooting, rooting_and_harness};
use super::values::{items, member, members};
use super::witnesses::{LibtestRoot, libtest_root};
use crate::json::Value;
use crate::selector::{
    self, Day, Registry, custom_harnesses, judge_ordinary, judge_registry, runs_custom_harness,
};
use crate::text::Text;

fn judged(error: selector::Error) -> Fault {
    match error {
        selector::Error::Refused(refusal) => Fault::new("Refusal", refusal.reason().clone()),
        selector::Error::Fault(sentence) => Fault::new("RuntimeError", sentence),
    }
}

fn name(text: &Text) -> Result<&str, Fault> {
    text.to_str()
        .ok_or_else(|| Fault::new("ValueError", format!("{} is no name", text.repr())))
}

fn names<'v>(value: &'v Value, what: &str) -> Result<Vec<&'v str>, Fault> {
    let mut found = Vec::new();
    for item in items(value, what)? {
        let Value::String(text) = item else {
            return Err(Fault::new(
                "TypeError",
                format!("{what} hold a value that is no string"),
            ));
        };
        found.push(name(text)?);
    }
    Ok(found)
}

/// The witnesses and ignores one target declares: `required` is its entry of the crate's
/// `required` map, and `ignored` its list of the crate's `ignored` map, empty where the map holds
/// no list for the target.
struct Declared<'v> {
    required: &'v Value,
    ignored: Vec<&'v str>,
}

impl<'v> Declared<'v> {
    fn of(inventory: &'v Value, krate: &str, target: &str) -> Result<Self, Fault> {
        let entry = member(member(inventory, "ordinary")?, krate)?;
        let required = member(member(entry, "required")?, target)?;
        let ignored = match members(member(entry, "ignored")?)?.get(target) {
            Some(list) => names(list, "the ignored tests")?,
            None => Vec::new(),
        };
        Ok(Self { required, ignored })
    }

    fn unbuilt(&self, arch: Arch) -> Result<Option<Vec<&'v str>>, Fault> {
        let Some(map) = members(self.required)?.get("unbuilt") else {
            return Ok(None);
        };
        match members(map)?.get(arch.name()) {
            Some(list) => names(list, "the unbuilt modules").map(Some),
            None => Ok(None),
        }
    }
}

/// `libtest_roots` returns the crate, the target and the root of each ordinary target that
/// requires witnesses and runs libtest: each crate of the inventory's `ordinary` in its order,
/// and each target of the crate's `required` in its order that the crate's manifest does not
/// declare with `harness = false`. A `[[test]]` table that sets `harness = false` sets the
/// target of its key aside, unless [`runs_libtest`] finds that another declaration roots
/// the target: a library of the table's key is listed where the table's tests are off,
/// since a command that names no kind then builds the library alone under the key.
///
/// # Errors
///
/// `libtest_roots` propagates the faults of [`libtest_root`] and of the manifest's read, and
/// returns an `AttributeError` fault for an `ordinary` entry or a `required` map that is no
/// object. For a target of a custom harness's key it propagates the faults of
/// [`rooting_and_harness`].
pub fn libtest_roots(
    top: &Path,
    inventory: &Value,
) -> Result<Vec<(String, String, LibtestRoot)>, Fault> {
    let mut roots = Vec::new();
    for (krate, declared) in members(member(inventory, "ordinary")?)?.iter() {
        let custom = custom_harnesses(top, krate).map_err(judged)?;
        let Some(required) = members(declared)?.get("required") else {
            continue;
        };
        for (target, _) in members(required)?.iter() {
            if runs_custom_harness(&custom, target) && !runs_libtest(top, krate, target)? {
                continue;
            }
            let (krate, target) = (name(krate)?, name(target)?);
            let root = libtest_root(top, krate, target)?;
            roots.push((krate.to_owned(), target.to_owned(), root));
        }
    }
    Ok(roots)
}

/// Whether the manifest of `krate` roots `target`, the key of a `[[test]]` table that sets
/// `harness = false`, at a root that a reader takes and that runs libtest: the table builds
/// no test executable for a command that names no kind, and the one candidate of the key
/// is another declaration, as the crate's library. A key that the table itself roots, one
/// with two candidates and one that the rooting refuses run no libtest target here, and a
/// name that holds a lone surrogate names none.
///
/// # Errors
///
/// The faults of [`rooting_and_harness`].
fn runs_libtest(top: &Path, krate: &Text, target: &Text) -> Result<bool, Fault> {
    let (Some(krate), Some(target)) = (krate.to_str(), target.to_str()) else {
        return Ok(false);
    };
    let (rooting, custom) = rooting_and_harness(top, krate, target, Kind::Every)?;
    let read = matches!(
        rooting,
        Rooting::First | Rooting::Binary | Rooting::Source(_) | Rooting::Tests
    );
    Ok(read && !custom)
}

/// `LaneJudge` checks ignored tests against the registry before checking the target's listings
/// against the inventory.
pub struct LaneJudge<'a> {
    inventory: &'a Value,
    registry: &'a Registry,
    today: Day,
}

impl<'a> LaneJudge<'a> {
    /// `inventory` is the declared inventory, `registry` the registry it was declared with, and
    /// `today` the day the registry's quarantine rows are read on.
    pub fn new(inventory: &'a Value, registry: &'a Registry, today: Day) -> Self {
        Self {
            inventory,
            registry,
            today,
        }
    }

    /// `lane_judgment` returns `None` when the selection judge credits the listing of `root`
    /// that holds `names` beside the ignored tests `ignored`, and the refusal's reason otherwise.
    /// `lane_judgment` parses both listings, checks the `--ignored` listing against the registry,
    /// then passes both to the ordinary judgment for the one crate and target with no entry,
    /// under `arch` when it names one.
    ///
    /// # Errors
    ///
    /// `lane_judgment` returns a `RuntimeError` fault for a fault of the selector.
    pub fn lane_judgment(
        &self,
        krate: &str,
        root: &LibtestRoot,
        names: &[String],
        ignored: &[String],
        arch: Option<Arch>,
    ) -> Result<Option<Text>, Fault> {
        let (list, ignores) = root.listings(names, ignored);
        let credited = || {
            let listing = selector::parse_listing(&Text::from(list), "--list")?;
            let ignored = selector::parse_listing(&Text::from(ignores), "--ignored")?;
            judge_registry(self.registry, &["ordinary"], None, &ignored, self.today)?;
            judge_ordinary(
                self.inventory,
                &[Text::from(krate)],
                &[Text::from(root.target())],
                &listing,
                &ignored,
                None,
                arch.map(Arch::name),
            )
            .map_err(|reported| reported.error)?;
            Ok(())
        };
        match credited() {
            Ok(()) => Ok(None),
            Err(selector::Error::Refused(refusal)) => Ok(Some(refusal.reason().clone())),
            Err(fault) => Err(judged(fault)),
        }
    }

    /// `compiled` judges the listing and ignored tests that `lane` produces for `arch`. It
    /// returns one diagnostic per refusal, in judgment order: first with `arch`, then without an
    /// architecture. The second judgment runs where the target declares no list of unbuilt
    /// modules for `arch`.
    fn compiled(
        &self,
        krate: &str,
        root: &LibtestRoot,
        lane: &LaneRoot<'_>,
        arch: Arch,
    ) -> Result<Vec<String>, Fault> {
        let declared = Declared::of(self.inventory, krate, root.target())?;
        let tests = names(member(declared.required, "tests")?, "the required tests")?;
        let modules = names(
            member(declared.required, "modules")?,
            "the required modules",
        )?;
        let unbuilt = declared.unbuilt(arch)?;
        let gated = unbuilt.as_deref().unwrap_or(&[]);
        let listing = lane.lane_listing(&tests, &modules, gated, arch)?;
        let ignored = lane.lane_ignores(&declared.ignored, arch)?;
        let place = format!("{krate}/{}", root.target());
        let mut problems = Vec::new();
        if let Some(reason) = self.lane_judgment(krate, root, &listing, &ignored, Some(arch))? {
            problems.push(format!("{place} on {}: {reason}", arch.name()));
        }
        if unbuilt.is_none()
            && let Some(reason) = self.lane_judgment(krate, root, &listing, &ignored, None)?
        {
            problems.push(format!(
                "{place} with no architecture, compiled for {}: {reason}",
                arch.name()
            ));
        }
        Ok(problems)
    }

    /// `compiled_listing` compiles the listing and the ignores of the libtest target `target`
    /// of `krate` from its root under `top`, with the witnesses the inventory declares for it,
    /// and judges them under `arch`. It returns `None` for credit and
    /// `<crate>/<target> on <arch>: <reason>` for a refusal.
    ///
    /// # Errors
    ///
    /// `compiled_listing` propagates the faults of [`libtest_root`], of the lane's readers and of
    /// [`LaneJudge::lane_judgment`], and returns a `KeyError` fault for a crate or a target the
    /// inventory does not declare.
    pub fn compiled_listing(
        &self,
        top: &Path,
        krate: &str,
        target: &str,
        arch: Arch,
    ) -> Result<Option<String>, Fault> {
        let root = libtest_root(top, krate, target)?;
        let problems = self.compiled(krate, &root, &root.lane(), arch)?;
        let judged = format!("{krate}/{target} on {}: ", arch.name());
        Ok(problems
            .into_iter()
            .find(|problem| problem.starts_with(&judged)))
    }

    /// `lane_listings` returns, for each architecture in the lane's order and each root of
    /// [`libtest_roots`] in its order, any refusal for the compiled listing judged under that
    /// architecture, followed, when the target omits the unbuilt-module list for that
    /// architecture, by any refusal for the same listing judged without an architecture,
    /// formatted as `<crate>/<target> with no architecture, compiled for <arch>: <reason>`.
    /// Targets of one root file, one root text and one module directory share one lane root.
    /// A fault names the target's own root file even when another root file has identical text.
    ///
    /// # Errors
    ///
    /// `lane_listings` propagates the faults of [`libtest_roots`], of the lane's readers and of
    /// [`LaneJudge::lane_judgment`].
    pub fn lane_listings(&self, top: &Path) -> Result<Vec<String>, Fault> {
        let roots = libtest_roots(top, self.inventory)?;
        let same = |left: &LibtestRoot, right: &LibtestRoot| {
            left.source() == right.source()
                && left.text() == right.text()
                && left.directory() == right.directory()
        };
        let first: Vec<usize> = (0..roots.len())
            .map(|at| (0..at).find(|&earlier| same(&roots[earlier].2, &roots[at].2)))
            .map(|earlier| earlier.unwrap_or(usize::MAX))
            .collect();
        let lanes: Vec<Option<LaneRoot<'_>>> = roots
            .iter()
            .zip(&first)
            .map(|((_, _, root), &earlier)| (earlier == usize::MAX).then(|| root.lane()))
            .collect();
        let mut problems = Vec::new();
        for arch in Arch::LANE {
            for (at, (krate, _, root)) in roots.iter().enumerate() {
                let shared = if first[at] == usize::MAX {
                    at
                } else {
                    first[at]
                };
                let lane = lanes[shared]
                    .as_ref()
                    .expect("the first root holds the lane");
                problems.extend(self.compiled(krate, root, lane, arch)?);
            }
        }
        Ok(problems)
    }
}
