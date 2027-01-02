//! [`Qualified`] judges one record of a lane that the inventory's `qualified` map declares, on a run
//! of that lane: the cases of the lane's entry, which the lane runs by their exact ids in one test
//! target. A case's outcome is the lane's own, through the shared judgment of the command. The
//! lanes are `long-run`, [`LONG_RUN_LANE`], and the nightly searches' lane, which a module of its
//! own states; each gives its job and its hosted job's steps.
//!
//! The recipe of a clean-tree run is the hosted job's two steps, of the lane and of the lane's
//! summary, as [`Qualified::hosted_steps`] holds them. The workflow's pins and its counts of Cargo's jobs
//! and of test threads are read of the judged commit's workflow, and the place of the native
//! install stays the caller's.
//! A mutant run reruns the record's cases, each in the lane's one target, selected by the package
//! alone as the lane selects it, and reads no witness line of a case.

use std::path::Path;

use super::admit::{Checkout, INVENTORY};
use super::command::judged;
use super::fault::Fault;
use super::pointer_links::{held, record, texts};
use super::rooting::names_library;
use super::row::{Arm, Run, Verdict};
use super::row_copy::Scratch;
use super::row_receipt::refusal;
use super::row_search_nightly::SEARCH_NIGHTLY;
use super::row_workspace::{
    Build, CONCISE, LIBRARY, Rerun, entries, housed, inherited, pin, pinned, rerun, rerunnable,
    stepped, surveyed, unlocked, unrerunnable, workflow,
};
use crate::environ;
use crate::json::{Text, Value};
use crate::tools::weaken_orderings::TERM;

#[cfg(test)]
#[path = "row_long_run_tests.rs"]
mod tests;

/// The arm of one qualified lane.
pub(super) struct Qualified {
    /// The lane's one job.
    pub(super) jobs: &'static [&'static str; 1],
    /// The two steps by which the hosted job runs the lane and then its summary, each as one command.
    pub(super) hosted_steps: [&'static str; 2],
    /// A record of the lane, and its test, whose names take no mutant run, since the known test
    /// needs tools that the lane's script puts in place.
    pub(super) tooled: Option<[&'static str; 2]>,
}

pub(super) const LONG_RUN: &str = "long-run";

/// The jobs that a [`Qualified`] arm serves.
pub(super) const QUALIFIED: [&str; 2] = [LONG_RUN, SEARCH_NIGHTLY];

/// The arm of the job [`LONG_RUN`].
pub(super) const LONG_RUN_LANE: Qualified = Qualified {
    jobs: &[LONG_RUN],
    hosted_steps: [
        "exec timeout --kill-after=60s 70m bash scripts/rust-lane.sh long-run",
        "exec bash scripts/rust-lane.sh summary long-run",
    ],
    tooled: Some([TOOLED, TOOLED_CASE]),
};

/// The names of the workflow's `env` block, beside its pins ([`pinned`]), whose values the lane's
/// steps run under.
const COUNTS: [&str; 2] = ["CARGO_BUILD_JOBS", "RUST_TEST_THREADS"];

/// The build of a rerun: the lane builds its target by its package alone, so the reproducer is
/// given no selection over the workspace's packages. The profile is the one that every arm's rerun
/// takes, with one value more than this lane's script sets, the debug information of build scripts,
/// procedural macros and their dependencies. It is no setting of the target itself, and the two
/// builds need not be the same. The watchdog of a case is the lane's own limit for its whole run, 30
/// minutes.
const RERUN_BUILD: Build = Build {
    reproducer_words: &["--watchdog", "1800"],
    lane_variables: |_| {},
};

/// The record of the lane whose known test needs tools of the lane's own, and that test: `quint`, which
/// the lane's script installs at its pin and puts first on the search path, and the trace writer,
/// which `KESTRIKE_REPLAY_TOOLS` can name and that script clears. Another record can list the
/// test, and a judged commit can hold it under another id in this record. Both are matched by name
/// alone, so a test of that id in another package or target is refused as well.
const TOOLED: &str = "grace-other-seed-traces-replay";
const TOOLED_CASE: &str = "grace::traces_of_sixteen_other_seeds_replay_against_the_grace_words";

/// `declared` is the package and the target of the `qualified` entry for the lane `job` in `inventory`,
/// by which the command judges a record of the job and the admission reads a row's link to one.
///
/// # Errors
///
/// The inventory holds no such entry with a package and a target, as the sentence returned says.
/// The catalog's admission then takes a record of the job over ordinary tests, whose run no rule
/// of the lane judges.
pub(super) fn declared<'a>(inventory: &'a Value, job: &str) -> Result<(&'a str, &'a str), String> {
    let lane = held(inventory, "qualified").and_then(|lanes| held(lanes, job));
    let named = |name: &str| match lane.and_then(|lane| held(lane, name)) {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    };
    (named("crate").zip(named("target"))).ok_or_else(|| {
        format!("{INVENTORY} declares no qualified lane {job} with a crate and a target")
    })
}

/// `reruns` is each case of the judge's record as the reproducer takes it, in the [`declared`]
/// package of `lane`. The target is the one that the lane's script selects by the declared
/// name: the package's library, [`LIBRARY`] to the reproducer, where the name is the crate's own
/// with each `-` as `_`, and otherwise the integration test of that name. The admission holds the
/// record's cases to the rows of the lane's entry.
///
/// # Errors
///
/// The refusals of [`declared`] and of [`rerunnable`]; the lane runs an integration test named
/// [`LIBRARY`], a word that the reproducer takes as the package's library; or the record is the
/// one of [`Qualified::tooled`], whatever its tests, or lists that test, in whatever target.
fn reruns<'a>(lane: &Qualified, run: &Run<'a>) -> Result<Vec<Rerun<'a>>, Fault> {
    let job = lane.jobs[0];
    let (package, named) = declared(&run.checkout.inventory, job).map_err(refusal)?;
    let target = match named {
        named if names_library(package, named) => LIBRARY,
        LIBRARY => {
            return Err(refusal(format!(
                "the lane {job} runs the integration test {LIBRARY} of {package}, and the reproducer takes the word {LIBRARY} as the package's library, so no rerun of it rejects a mutant"
            )));
        }
        named => named,
    };
    let id = run.judge.record().unwrap_or_default();
    let own = record(&run.checkout.catalog, id)?.and_then(|own| texts(held(own, "tests")));
    let own = own.unwrap_or_default();
    if let Some([reserved, _]) = lane.tooled
        && id == reserved
    {
        return Err(refusal(format!(
            "no mutant is rerun for the record {id}: the name is reserved, since its known test needs tools that the lane's script puts in place"
        )));
    }
    if let Some([_, reserved_case]) = lane.tooled
        && own.contains(&reserved_case)
    {
        return Err(refusal(format!(
            "the record {id} takes no mutant run: it lists the test {reserved_case}, a name that is reserved, since the known test of it starts the Quint and the trace writer that the lane's script puts in place, and a rerun would start the caller's"
        )));
    }
    let own = own.into_iter().map(|test| Rerun {
        package,
        target,
        test,
    });
    rerunnable(run, own.collect())
}

impl Arm for Qualified {
    fn jobs(&self) -> &'static [&'static str] {
        self.jobs
    }

    fn entry(&self, _checkout: &Checkout<'_>, name: &str) -> Result<String, Fault> {
        Ok(format!("{name} ... ok"))
    }

    fn recipe(
        &self,
        run: &Run<'_>,
        copy: &Scratch<'_>,
        evidence: &Path,
    ) -> Result<Option<String>, Fault> {
        let workflow = workflow(run)?;
        let mut environ = inherited(run.environ)?;
        housed(&mut environ, run.environ, &copy.fresh("home")?);
        environ::set(&mut environ, "EVIDENCE", evidence.into());
        for (name, value) in TERM.into_iter().chain([CONCISE]) {
            environ::set(&mut environ, name, value.into());
        }
        pinned(&mut environ, &workflow)?;
        let stated = entries(&workflow)?;
        for name in COUNTS {
            environ::set(&mut environ, name, pin(&stated, name)?.into());
        }
        unlocked(&environ, copy)?;
        let stopped = stepped(copy, &environ, &self.hosted_steps, None, true)?;
        if stopped.is_some() {
            return Ok(stopped);
        }
        copy.stands()?;
        let checkout_top = copy.tree();
        let checkout = Checkout::read(&checkout_top)?;
        let (job, revision) = (Text::from(self.jobs[0]), Text::from(run.commit));
        let lane = ("receipt", &job, None, evidence, None, false);
        judged(&checkout, lane, Vec::new(), &revision, &environ)?;
        Ok(None)
    }

    fn planned(
        &self,
        run: &Run<'_>,
        mutant: bool,
    ) -> Result<Result<Option<String>, String>, Fault> {
        declared(&run.checkout.inventory, self.jobs[0]).map_err(refusal)?;
        if !mutant {
            return Ok(Ok(None));
        }
        let tests = reruns(self, run)?;
        let listing = match surveyed(run)? {
            Ok(listing) => listing,
            Err(interrupted) => return Ok(Err(interrupted)),
        };
        let first = tests.first();
        match first.and_then(|first| unrerunnable(&listing, first.package, first.target)) {
            Some(reason) => Err(refusal(reason)),
            None => Ok(Ok(None)),
        }
    }

    fn mutant(&self, run: &Run<'_>) -> Result<Result<Verdict, String>, Fault> {
        let tests = reruns(self, run)?;
        Scratch::within(run.top, run.environ, run.commit, |copy| {
            rerun(run, copy, &tests, &RERUN_BUILD).map(Ok)
        })
    }
}
