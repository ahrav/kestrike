//! [`Kani`] judges one record of the job `kani` on a run of the record's profile.
//!
//! A clean-tree run takes the hosted job's two steps, as [`HOSTED_STEPS`] holds them. A mutant
//! run takes the declaration and the install of Kani from a scratch copy of the judged commit,
//! changes the mutant's line there and starts Kani on each harness of the record by itself, in the
//! words of the lane's batches; its output is read by the lane's own judge.
//! Both keep the caller's home directory, below which the lane installs the Kani release that
//! the judged commit's workflow pins, and take what stands there as the lane takes it.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use super::admit::Checkout;
use super::checker::{Checker, judge_fault};
use super::evidence::read_once;
use super::fault::Fault;
use super::pointer_items::cases;
use super::pointer_links::held;
use super::row::{Arm, Run, Verdict, ran_on};
use super::row_copy::Scratch;
use super::row_receipt::{Outcome, refusal};
use super::row_tlc::{own, whole};
use super::row_workspace::{
    CONCISE, Ended, HOMES, STREAM_LIMIT, alone, child, entries, first_ended, inherited, mutated,
    pin, stepped, workflow,
};
use crate::environ::{self, Environ};
use crate::genmc::configuration::shapes_as_variable;
use crate::json::{self, Text, Value};
use crate::kani::evidence::Evidence;
use crate::kani::output::{FAILED_CHECK, failed_checks, judge_batch, listed};
use crate::kani::surface::{check_config, check_kani_config};
use crate::kani::{Declaration, command_head, declaration};
use crate::paths::realpath;
use crate::tools::cargo_config::LIMIT;
use crate::tools::weaken_orderings::TERM;

#[cfg(test)]
#[path = "row_kani_tests.rs"]
mod tests;

/// The arm of the job [`KANI`].
pub(super) struct Kani;

pub(super) const KANI: &str = "kani";

/// The two steps by which the hosted job runs the lane and then its summary, each as one command
/// with the profile as its argument.
const HOSTED_STEPS: [&str; 2] = [
    "exec timeout --kill-after=60s 485m bash scripts/rust-lane.sh kani \"$1\"",
    "exec bash scripts/rust-lane.sh summary kani \"$1\"",
];

/// The workflow's name of the Kani release.
const RELEASE: &str = "KANI";

/// The names of the workflow's `env` block whose values the lane and a rerun run under.
const WORKFLOW_VALUES: [&str; 4] = ["STABLE", "NIGHTLY", RELEASE, "CARGO_BUILD_JOBS"];

/// The caller's variables, beside those that shape a build and those of [`NATIVE`], which neither
/// run is given: the toolchain in the place of the one that Kani compiles with, the directory that
/// the lane puts its build in and clears, and the workers and the total time of its batches.
const WITHHELD: [&str; 4] = ["RUSTUP_TOOLCHAIN", "RUNNER_TEMP", "KANI_JOBS", "KANI_TOTAL"];

/// How the variables begin by which a caller turns the build script of the native bindings from the
/// build that the lane makes.
const NATIVE: &str = "SPDK_SYS_";

/// Where the lane keeps its Kani releases below the home directory.
const RELEASES: &str = ".cache/kestrike-kani";

/// The step by which the lane installs the pinned Kani, under the lane's own limit for it.
const PROVISION: &str =
    "exec timeout --kill-after=60s 40m bash scripts/rust-lane.sh kani-toolchain";

/// The run of one harness, its two streams in one as the lane records them. The limit is the
/// lane's total for the whole `pr` profile.
const HARNESS: &str = "exec timeout --kill-after=60s 72m \"$@\" 2>&1";

/// The status by which `timeout` says that a limit has passed.
const TIMED_OUT: i32 = 124;

/// The status by which `cargo kani` says that a harness failed.
const FAILED: i32 = 1;

/// What the run of one harness on the mutated copy shows.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Verified,
    /// The harness failed the check that the row's expected text describes: the line that says so.
    Rejected(String),
    /// Every other end, in the words of the lane's judge.
    Unrelated(String),
}

/// `environment` is the caller's environment for the lane's steps and for a rerun, without what
/// shapes a build and without [`WITHHELD`], under the judged commit's [`WORKFLOW_VALUES`].
///
/// # Errors
///
/// The refusals of [`inherited`], and those of [`entries`] and [`pin`] for a workflow that states
/// one of the values in no form they read.
fn environment(run: &Run<'_>) -> Result<Environ, Fault> {
    let mut environ = inherited(run.environ)?;
    environ.retain(|(name, _)| {
        let name = name.to_string_lossy();
        !(shapes_as_variable(&name)
            || name.starts_with("CARGO_ALIAS_")
            || name.starts_with(NATIVE)
            || WITHHELD.contains(&&*name))
    });
    for (name, value) in TERM.into_iter().chain([CONCISE]) {
        environ::set(&mut environ, name, value.into());
    }
    let stated = entries(&workflow(run)?)?;
    for name in WORKFLOW_VALUES {
        environ::set(&mut environ, name, pin(&stated, name)?.into());
    }
    Ok(environ)
}

/// `configured` holds the Cargo configuration in effect for `copy` to the two rules by which the
/// lane's judge reads the one that the lane records, ahead of a run that it would refuse.
///
/// # Errors
///
/// The configuration cannot be read, or the judge refuses it.
fn configured(environ: &Environ, copy: &Scratch<'_>) -> Result<(), Fault> {
    let ruled = "no entry of it that shapes the build of a harness is ruled out";
    let config = copy.config(environ, LIMIT, "no run of Kani", ruled)?;
    let directory = copy.fresh("configuration")?;
    let path = directory.join("cargo-config.json");
    let config = json::text(&Value::Object(config));
    fs::write(&path, config).map_err(|error| Fault::system(&path, &error))?;
    let evidence = Evidence::new(&directory);
    check_config(&evidence)
        .and_then(|()| check_kani_config(&evidence))
        .map_err(|refused| {
            refusal(format!(
                "no run of Kani: {refused}; take the entry out of the configuration file in effect for the scratch copy that holds it"
            ))
        })
}

/// `installed` puts the Kani that [`PROVISION`] leaves below the home directory of `environ` in
/// its place, as the lane does ahead of its batches, and bounds the allocator's arenas as the
/// lane bounds them.
///
/// # Errors
///
/// `environ` names no home directory, or its search path holds a name that no path can hold.
fn installed(environ: &mut Environ, release: &OsStr) -> Result<(), Fault> {
    let named = |name: &str| environ::get(environ, name).filter(|value| !value.is_empty());
    let home = named("HOME").ok_or_else(|| {
        refusal("the environment names no HOME, below which the lane installs Kani")
    })?;
    let root = Path::new(home).join(RELEASES).join(release);
    let path = named("PATH").cloned().unwrap_or_default();
    let path =
        std::env::join_paths(std::iter::once(root.join("bin")).chain(std::env::split_paths(&path)))
            .map_err(|error| refusal(format!("the search path of a run of Kani: {error}")))?;
    environ::set(environ, "KANI_HOME", root.join("home").into());
    environ::set(environ, "PATH", path);
    environ::set(environ, "MALLOC_ARENA_MAX", "2".into());
    Ok(())
}

/// `words` is the lane's command for a batch of the one harness `harness` at two workers, the
/// fewest that the judge credits, built into `target`.
fn words(declared: &Declaration, harness: &str, target: &Path) -> Vec<OsString> {
    let package = match &declared.package {
        Some(Value::String(package)) => package.to_str().unwrap_or_default(),
        _ => "",
    };
    let mut words: Vec<OsString> = command_head(package).map(OsString::from).into();
    let named = ["--harness", harness, "-j", "2", "--output-format", "terse"];
    words.extend(named.map(OsString::from));
    words.extend(["--target-dir".into(), target.into()]);
    words.extend(["-Z", "unstable-options", "--cbmc-args"].map(OsString::from));
    words.extend(declared.cbmc.iter().map(OsString::from));
    words
}

/// `answer` reads the `output` of the run of `harness` that ended with `status`. The harness
/// verifies where the lane's judge credits it. It rejects the mutant where that run went to its end
/// and failed, by [`failed_checks`], and the description of one of the failed checks is `expect`,
/// byte for byte.
fn answer(
    declared: &Declaration,
    harness: &str,
    status: i32,
    output: &[u8],
    expect: &str,
) -> Answer {
    let Ok(output) = std::str::from_utf8(output) else {
        return Answer::Unrelated(format!("what the run of {harness} printed is no UTF-8"));
    };
    let version = Text::from(format!(
        "Kani Rust Verifier {} (cargo plugin)",
        declared.kani
    ));
    let (names, code) = ([harness.to_owned()], u64::from(status.unsigned_abs()));
    let refused = match judge_batch(declared, &version, &names, code, output) {
        Ok(_) => return Answer::Verified,
        Err(refused) => refused.to_string(),
    };
    if status != FAILED {
        return Answer::Unrelated(refused);
    }
    match failed_checks(declared, &version, harness, code, output) {
        Ok(failed) if failed.iter().any(|description| description == expect) => {
            Answer::Rejected(format!("{FAILED_CHECK}{expect}"))
        }
        Ok(failed) => Answer::Unrelated(format!(
            "{refused}, none of which is the row's: {}",
            listed(failed.iter().take(3).map(String::as_str))
        )),
        Err(why) => Answer::Unrelated(format!("{refused}; {why}")),
    }
}

/// `stopped` is the code and the reason of a child that a limit or a signal ended ahead of its
/// answer, and `None` for every other end.
fn stopped(ended: &Ended) -> Option<(&'static str, String)> {
    match ended {
        Ended::Signal(signal) => Some(("interrupted", format!("signal {signal}"))),
        Ended::Exit(TIMED_OUT) => Some(("timeout", "its limit passed".to_owned())),
        Ended::Exit(status) if !(0..=128).contains(status) => {
            let why = format!("status {status}, by which a signal ended it");
            Some(("interrupted", why))
        }
        Ended::Exit(_) => None,
    }
}

/// `harnesses` is each harness that the judge's record names, once, its tests and then those of its
/// controls, in the record's order, by [`cases`]. The admission holds each to the profile's own in
/// the lane's declaration.
///
/// # Errors
///
/// The refusals of [`own`], and the record names no harness, so that no run of it rejects a mutant.
fn harnesses<'a>(run: &Run<'a>) -> Result<Vec<&'a str>, Fault> {
    let named = cases(own(run, KANI)?);
    let harnesses: Vec<&str> = named.into_iter().filter_map(Text::to_str).collect();
    match harnesses.is_empty() {
        false => Ok(harnesses),
        true => Err(refusal(format!(
            "the selection {} holds no harness to run, so no run of it rejects a mutant",
            run.judge.subject()
        ))),
    }
}

/// `unbuilt` takes away the directory `target` of the copy's worktree, where the launcher builds the
/// tools that the lane's script starts. A judged commit that holds a file below it is refused behind
/// the step, since the file goes as well and the comparison with the commit misses it. A link at that
/// name is removed itself.
///
/// # Errors
///
/// The directory or an entry of it cannot be removed.
fn unbuilt(copy: &Scratch<'_>) -> Result<(), Fault> {
    let built = copy.tree().join("target");
    match fs::remove_dir_all(&built) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        removed => removed.map_err(|error| Fault::system(&built, &error)),
    }
}

/// `apart` refuses a stored run whose evidence and a directory that the lane's install step writes to
/// lie one inside the other, by their resolved paths: the homes of the toolchain manager and of Cargo,
/// and the lane's Kani releases, of which the step removes the one that it installs.
///
/// # Errors
///
/// The overlap, by both paths, or a path that cannot be resolved.
fn apart(run: &Run<'_>) -> Result<(), Fault> {
    let named = |name: &str| environ::get(run.environ, name).filter(|value| !value.is_empty());
    let (Some(stored), Some(home)) = (named("EVIDENCE"), named("HOME")) else {
        return Ok(());
    };
    let resolved = |path: &Path| realpath(path).map_err(|error| Fault::system(path, &error));
    let (stored, home) = (resolved(Path::new(stored))?, Path::new(home));
    let homes = HOMES.map(|(name, below)| named(name).map_or(home.join(below), PathBuf::from));
    for written in homes.into_iter().chain([home.join(RELEASES)]) {
        let written = resolved(&written)?;
        if stored.starts_with(&written) || written.starts_with(&stored) {
            return Err(refusal(format!(
                "the stored run {} and {}, where the lane's step installs, lie one inside the other, and an install can remove files of the run: keep the run elsewhere",
                stored.display(),
                written.display()
            )));
        }
    }
    Ok(())
}

/// `rerun` installs Kani by the lane's own step in `copy`, applies the row's mutant there and runs each
/// of [`harnesses`], in order: a mismatch at the first harness that rejects the mutant, credited where
/// each one verifies, and incomplete where a limit or a signal ends the install or a harness. The
/// declaration and the installer are the copy's ahead of the mutant, so neither a change of the
/// checkout nor the mutant is in them. The copy is held to the judged commit behind the install, and
/// behind each harness to that commit but for the mutant's one line, ahead of every use of what the
/// child said.
///
/// # Errors
///
/// The refusals of [`mutated`], [`alone`], [`environment`], [`configured`], [`unbuilt`], [`installed`]
/// and [`harnesses`]; the lane's step installs no Kani or changes the copy; or a harness ends in
/// another way than by verifying or by the row's check, a build that fails among them, and none
/// rejects the mutant.
fn rerun(run: &Run<'_>, copy: &Scratch<'_>) -> Result<Verdict, Fault> {
    let declared = declaration(&copy.tree()).map_err(judge_fault)?;
    let harnesses = harnesses(run)?;
    let mut environ = environment(run)?;
    // The lane's script makes the directory that `EVIDENCE` names, and one in the copy where it
    // names none. The caller's can be a stored run's.
    environ::set(&mut environ, "EVIDENCE", copy.fresh("evidence")?.into());
    configured(&environ, copy)?;
    let tree = copy.tree();
    let beside = tree.parent().unwrap_or(&tree);
    let incomplete = |what: &str, (code, why): (&str, String)| {
        let reason = format!("{what} stopped: {why}");
        Verdict::ended(run.judge, Outcome::Incomplete, code, &reason)
    };
    let step = ["/bin/sh", "-c", PROVISION].map(OsStr::new);
    let ended = child(copy, "lane-0", &step, &environ)?;
    unbuilt(copy)?;
    copy.held()?;
    if let Some(other) = copy.differs(None)? {
        return Err(refusal(format!(
            "the scratch copy differs from the judged commit at {other} behind the lane's install step"
        )));
    }
    if let Some(stop) = stopped(&ended) {
        return Ok(incomplete("the install of Kani", stop));
    }
    let release = environ::get(&environ, RELEASE).cloned().unwrap_or_default();
    if ended != Ended::Exit(0) {
        return Err(refusal(format!(
            "the lane's step installs no Kani {}: {}",
            release.display(),
            first_ended(beside)
        )));
    }
    installed(&mut environ, &release)?;
    let changed = mutated(run, copy)?;
    alone(run, copy, &changed)?;
    let mut unrelated = None;
    for (at, harness) in harnesses.iter().enumerate() {
        // A build of the mutated copy can leave a link at the directory's name, below which
        // the next one would write outside the copy.
        let target = copy.made("kani-target")?;
        let words = words(&declared, harness, &target);
        let mut argv = ["/bin/sh", "-c", HARNESS, "harness"]
            .map(OsStr::new)
            .to_vec();
        argv.extend(words.iter().map(OsString::as_os_str));
        let name = format!("harness-{at}");
        let ended = child(copy, &name, &argv, &environ)?;
        alone(run, copy, &changed)?;
        let status = match (stopped(&ended), ended) {
            (None, Ended::Exit(status)) => status,
            (stop, _) => {
                let stop = stop.unwrap_or_default();
                return Ok(incomplete(&format!("the run of {harness}"), stop));
            }
        };
        let output = read_once(beside, format!("{name}.stdout"), STREAM_LIMIT)?;
        let expect = run.mutant.expect;
        match answer(&declared, harness, status, &output, expect) {
            Answer::Verified => {}
            Answer::Rejected(said) => {
                return Ok(Verdict {
                    outcome: Outcome::Mismatch,
                    detail: format!("{harness} FAILED: {expect}"),
                    said,
                });
            }
            Answer::Unrelated(why) => {
                unrelated.get_or_insert(why);
            }
        }
    }
    if let Some(why) = unrelated {
        return Err(refusal(format!(
            "no harness of the record fails the check of the row's expected text, and one does not verify, which is no rejection through the row's own check: {why}"
        )));
    }
    let passed = harnesses.iter().map(|harness| format!("{harness} ... ok"));
    let passed: Vec<String> = passed.collect();
    Ok(Verdict {
        outcome: Outcome::Credited,
        detail: format!(
            "the mutant survived at {}; {}",
            run.commit,
            passed.join("; ")
        ),
        said: String::new(),
    })
}

impl Arm for Kani {
    fn jobs(&self) -> &'static [&'static str] {
        &[KANI]
    }

    fn declared(&self) -> Vec<&'static str> {
        let checker = Checker::of(KANI).expect("the Kani lane has a checker");
        vec![checker.declaration()]
    }

    /// `bound` holds the stored run to `commit` by its commit record and returns no digest: the
    /// lane's receipt binds none of that record. It binds the lane's run record, which states
    /// the revision and a clean tree for each batch, and the lane's judge holds both to `commit`
    /// where the command derives the receipt.
    ///
    /// # Errors
    ///
    /// The refusal of [`ran_on`].
    fn bound(&self, commit: &str, evidence: &Path) -> Result<Option<String>, Fault> {
        ran_on(commit, evidence).map(|_| None)
    }

    fn entry(&self, _checkout: &Checkout<'_>, name: &str) -> Result<String, Fault> {
        Ok(format!("{name} ... ok"))
    }

    /// `attributed` gives the reason by which the lane's judge refused the run for a harness that the
    /// row's own record names: the reason opens with that harness. The receipt of a run refused for
    /// another harness, or for the profile as a whole, lists no harness either, so the record's
    /// harnesses read there as missing though they may have verified.
    ///
    /// # Errors
    ///
    /// The refusal of the TLC arm for a run that its judge refused as a whole.
    fn attributed(&self, run: &Run<'_>, receipt: &Value) -> Result<Option<String>, Fault> {
        let reason = held(receipt, "selection").and_then(|selection| held(selection, "reason"));
        let reason = match reason {
            Some(Value::String(reason)) => reason.to_str().unwrap_or_default(),
            _ => "",
        };
        let refused = |harness: &&str| {
            let rest = reason.strip_prefix(*harness);
            rest.is_some_and(|rest| rest.starts_with(' '))
        };
        match harnesses(run)?.iter().any(refused) {
            true => Ok(Some(reason.to_owned())),
            false => whole(receipt).map(|()| None),
        }
    }

    fn recipe(
        &self,
        run: &Run<'_>,
        copy: &Scratch<'_>,
        evidence: &Path,
    ) -> Result<Option<String>, Fault> {
        let module = run.judge.module.unwrap_or_default();
        let mut environ = environment(run)?;
        environ::set(&mut environ, "EVIDENCE", evidence.into());
        configured(&environ, copy)?;
        stepped(copy, &environ, &HOSTED_STEPS, Some(module), false)
    }

    fn planned(
        &self,
        run: &Run<'_>,
        mutant: bool,
    ) -> Result<Result<Option<String>, String>, Fault> {
        own(run, KANI)?;
        environment(run)?;
        if mutant {
            harnesses(run)?;
            apart(run)?;
            let expect = run.mutant.expect;
            if expect != expect.trim() || expect.lines().count() != 1 {
                return Err(refusal(format!(
                    "the row expects {expect:?}, and a failed check is compared by its whole description, which is one line with no blank at either end"
                )));
            }
        }
        Ok(Ok(None))
    }

    fn mutant(&self, run: &Run<'_>) -> Result<Result<Verdict, String>, Fault> {
        Scratch::within(run.top, run.environ, run.commit, |copy| {
            rerun(run, copy).map(Ok)
        })
    }
}
