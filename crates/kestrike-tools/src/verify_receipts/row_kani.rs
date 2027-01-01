//! [`Kani`] judges one record of the job `kani` on a run of the record's profile.
//!
//! A clean-tree run takes the hosted job's two steps, as [`HOSTED_STEPS`] holds them. A mutant
//! run starts Kani on each harness of the record by itself, in a scratch copy with the mutant's
//! line, in the words of the lane's batches, and its output is read by the lane's own judge.
//! Both keep the caller's home directory, below which the lane installs the Kani release that
//! the judged commit's workflow pins, and take what stands there as the lane takes it.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use super::admit::Checkout;
use super::checker::{Checker, judge_fault};
use super::evidence::read_once;
use super::fault::Fault;
use super::pointer_links::{held, texts};
use super::row::{Arm, Run, Verdict, ran_on};
use super::row_copy::Scratch;
use super::row_receipt::{Outcome, refusal};
use super::row_tlc::{own, whole};
use super::row_workspace::{
    CONCISE, Ended, STREAM_LIMIT, alone, child, entries, first_ended, inherited, mutated, pin,
    stepped, workflow,
};
use crate::environ::{self, Environ};
use crate::genmc::configuration::shapes_as_variable;
use crate::genmc::refusal::{Code, Error};
use crate::json::{self, Text, Value};
use crate::kani::evidence::Evidence;
use crate::kani::output::{blocks, judge_batch};
use crate::kani::surface::{check_config, check_kani_config};
use crate::kani::{Declaration, command_head, declaration};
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

/// The caller's variables, beside those that shape a build, which neither run is given: the
/// toolchain in the place of the one that Kani compiles with, the directory that the lane puts
/// its build in and clears, and the workers and the total time of its batches.
const WITHHELD: [&str; 4] = ["RUSTUP_TOOLCHAIN", "RUNNER_TEMP", "KANI_JOBS", "KANI_TOTAL"];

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

/// What stands ahead of the description of a failed check in a harness's result.
const FAILED_CHECK: &str = "Failed Checks: ";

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
    let root = Path::new(home).join(".cache/kestrike-kani").join(release);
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
/// verifies where the lane's judge credits it. It rejects the mutant where that judge reads the
/// whole result of a failed harness, and the result names a failed check whose description is
/// `expect` and no more.
fn answer(
    declared: &Declaration,
    harness: &str,
    status: i32,
    output: &str,
    expect: &str,
) -> Answer {
    let version = Text::from(format!(
        "Kani Rust Verifier {} (cargo plugin)",
        declared.kani
    ));
    let (names, code) = ([harness.to_owned()], u64::from(status.unsigned_abs()));
    let refused = match judge_batch(declared, &version, &names, code, output) {
        Ok(_) => return Answer::Verified,
        Err(refused) => refused,
    };
    let mismatch = matches!(&refused, Error::Refusal(refused) if refused.code() == Code::Mismatch);
    let line = format!("{FAILED_CHECK}{expect}");
    let named = mismatch && status == FAILED && {
        let found = blocks(output).map(|mut blocks| blocks.found.remove(harness));
        matches!(found, Ok(Some(lines)) if lines.contains(&line))
    };
    match named {
        true => Answer::Rejected(line),
        false => Answer::Unrelated(refused.to_string()),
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

/// `harnesses` is each harness of the judge's record, in the record's order. The admission holds
/// each to the profile's own in the lane's declaration.
///
/// # Errors
///
/// The refusals of [`own`], and the record names no harness, so that no run of it rejects a mutant.
fn harnesses<'a>(run: &Run<'a>) -> Result<Vec<&'a str>, Fault> {
    let harnesses = texts(own(run, KANI)?.get("tests")).unwrap_or_default();
    match harnesses.is_empty() {
        false => Ok(harnesses),
        true => Err(refusal(format!(
            "the selection {} holds no harness to run, so no run of it rejects a mutant",
            run.judge.subject()
        ))),
    }
}

/// `unbuilt` takes away the directory `target` of the copy's worktree, where the launcher builds the
/// tools that the lane's script starts. The judged commit holds nothing of it, and [`alone`] refuses
/// every file that the commit does not hold. A link at that name is removed itself.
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

/// `rerun` applies the row's mutant in `copy` and runs each harness of the judge's record there,
/// in order, under the Kani that the lane's own step installs: a mismatch at the first harness
/// that rejects the mutant, credited where each one verifies, and incomplete where a limit or a
/// signal ends the install or a harness. The declaration is read of the checkout, which the
/// command holds to the judged commit, and nothing about a harness of the copy. The copy is held to
/// the judged commit, but for the mutant's one line, behind each child and ahead of every use of
/// what the child said.
///
/// # Errors
///
/// The refusals of [`mutated`], [`alone`], [`environment`], [`configured`], [`unbuilt`], [`installed`] and
/// [`harnesses`]; the lane's step installs no Kani; or a harness ends in another way
/// than by verifying or by the row's check, a build that fails among them, and none rejects the
/// mutant.
fn rerun(run: &Run<'_>, copy: &Scratch<'_>) -> Result<Verdict, Fault> {
    let declared = declaration(run.top).map_err(judge_fault)?;
    let harnesses = harnesses(run)?;
    let changed = mutated(run, copy)?;
    alone(run, copy, &changed)?;
    let mut environ = environment(run)?;
    configured(&environ, copy)?;
    let tree = copy.tree();
    let beside = tree.parent().unwrap_or(&tree);
    let incomplete = |what: &str, (code, why): (&str, String)| {
        let reason = format!("{what} stopped: {why}");
        Verdict::ended(run.judge, Outcome::Incomplete, code, &reason)
    };
    // The lane's script makes the directory that `EVIDENCE` names, and one in the copy where it
    // names none. The caller's can be a stored run's.
    environ::set(&mut environ, "EVIDENCE", copy.fresh("evidence")?.into());
    let step = ["/bin/sh", "-c", PROVISION].map(OsStr::new);
    let ended = child(copy, "lane-0", &step, &environ)?;
    unbuilt(copy)?;
    alone(run, copy, &changed)?;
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
        let output = String::from_utf8_lossy(&output);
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

    /// `attributed` keeps a mismatch where the lane's judge refused the run for a harness of the
    /// row's own record, which its reason opens with. The receipt of a run refused for another
    /// harness, or for the profile as a whole, lists no harness either, so the record's harnesses
    /// read there as missing though they may have verified.
    ///
    /// # Errors
    ///
    /// The refusal of the TLC arm for a run that its judge refused as a whole.
    fn attributed(&self, run: &Run<'_>, receipt: &Value) -> Result<(), Fault> {
        let reason = held(receipt, "selection").and_then(|selection| held(selection, "reason"));
        let reason = match reason {
            Some(Value::String(reason)) => reason.to_str().unwrap_or_default(),
            _ => "",
        };
        let harnesses = texts(own(run, KANI)?.get("tests")).unwrap_or_default();
        let refused = |harness: &&str| {
            let rest = reason.strip_prefix(*harness);
            rest.is_some_and(|rest| rest.starts_with(' '))
        };
        match harnesses.iter().any(refused) {
            true => Ok(()),
            false => whole(receipt),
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
        }
        Ok(Ok(None))
    }

    fn mutant(&self, run: &Run<'_>) -> Result<Result<Verdict, String>, Fault> {
        Scratch::within(run.top, run.environ, run.commit, |copy| {
            rerun(run, copy).map(Ok)
        })
    }
}
