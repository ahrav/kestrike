//! The `workspace` arm of the command `row`: the entry of a test in a credited detail line, the
//! lane's own recipe and receipt step for a clean-tree run, and the mutant run, which reruns
//! the selection's tests in a scratch copy through the tool `reproduce-test`.
//!
//! Invariants: every child the arm starts runs in the scratch copy's worktree with its streams
//! and its build directory beside it, and inherits no variable of the caller's whose name
//! opens with `CARGO_PROFILE_`, by which a caller's environment sets a value of a Cargo
//! profile. A rerun builds a mutated copy as the lane builds the
//! judged commit: under the toolchain that the judged commit's workflow states as `STABLE`
//! and the lane's values of the dev profile, the only values of a profile that its
//! environment holds, and over the workspace's packages, the selection
//! of the lane's `test --locked --workspace`, so that the rerun's test executable holds each
//! package with the features that the workspace's members ask of it, and with them the code
//! that a sibling of the test's package turns on. The command's own two children, the
//! reading of a package's targets and
//! the reproducer, run under a home directory of their copy's own, made beside the copy's
//! worktree for the caller alone, as the lane's steps do, and read the caller's homes of the
//! toolchain manager and of Cargo. A rerun takes a test in a target of the judged
//! commit: the judge's own for exact tests, and for a record's test the one target of its
//! package that Cargo tests and whose test executable bears the name the declared inventory
//! lists the test under. A mutant run ends as a mismatch only at a selected test
//! that the reproducer reports as failed, that the attempt's own outcome lines report as the
//! one test that failed, and whose stored output holds the row's expected text
//! outside the lines the test harness prints around a failure and, where the attempt reports
//! a second test, inside the one block that the header of the selected test's captured output
//! opens. The same test then runs once more with the row's old text in place, and the mismatch
//! stands only where that run passes and prints the row's expected text on neither stream. A
//! mismatch's detail, which its receipt's key holds, is the test's id and the row's
//! expected text, and the test's line that holds the text stands in the report beside it.
//!
//! Limits: the arm gives its Cargo the workflow's toolchain as `RUSTUP_TOOLCHAIN`, by
//! [`built`], which a Cargo that rustup starts reads and no other. For a caller whose `cargo`
//! on the search path is no rustup proxy, a rerun builds with that Cargo, and the reading of
//! the judged commit's targets for a selection of exact tests asks it, whatever the workflow
//! pins: the arm binds no executable.
//!
//! The image that runs `row` derives the workspace lane's receipt from the run's
//! evidence by the code compiled into it, the verifier's derivation and the selection judge,
//! over the judged commit's inventory, registry and catalog. A row is judged at a commit
//! whose sources of that derivation are the image's: the tools crate's sources under
//! `crates/kestrike-tools/src/verify_receipts/` and `crates/kestrike-tools/src/selector/`,
//! with the modules of the crate that they call, by which the judged commit's own build
//! lists and judges the lane's run and, for a stored run, saved the lane's receipt; and
//! `scripts/rust-lane.sh`, which writes the evidence files that the derivation reads. The
//! commit the image was built from is one such commit. At a commit where they conflict in a
//! way that the standing checks detect (an evidence file that the derivation does not read
//! as the lane's, a listing or a run that the image's selection judge refuses, a saved
//! receipt that differs from the derived one) `row` ends at exit 2, writes no receipt and
//! credits nothing. That exit is the tool's refusal, and no verdict on the row or on the
//! evidence. The arm compares no list of sources, so an exit 0 does not show that every
//! such source is equal.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use super::admit::{Checkout, INVENTORY, WORKFLOW};
use super::command::{UNREAD_RUN, judged};
use super::completion::Completion;
use super::credit::{NO_CONTRACT_LINE, Refused, UNBOUND_DIGEST};
use super::evidence::read_once;
use super::fault::Fault;
use super::pointer::{self, WORKSPACE};
use super::pointer_links::{Selection, record, text, texts};
use super::row::{Arm, LOCK, Run, Verdict};
use super::row_copy::Scratch;
use super::row_receipt::{Outcome, absolute, failed_write, refusal};
use super::shared::dict_of;
use super::starts::STARTUP_FILES;
use super::unheld::LANE_SCRIPT;
use crate::environ::{self, Environ};
use crate::hit_gate;
use crate::json::{self, Integer, Text, Value};
use crate::plants::LOCKFILE_PATH;
use crate::process::{self, INTERRUPT, Leader};
use crate::python;
use crate::red_green::evidence::STREAMS;
use crate::red_green::expected::{heads, unframed};
use crate::red_green::runner::{INTERRUPTED, NOT_REPRODUCED, REPRODUCED, WATCHDOG};
use crate::selector::{self, Line, Summary, parse_summaries};
use crate::test_run::{Stop, Supervised, supervised};
use crate::text::strip_str;
use crate::tools::cargo_config::LIMIT;
use crate::tools::weaken_orderings::{NATIVE, TERM, scalars};

#[cfg(test)]
#[path = "row_workspace_tests.rs"]
mod tests;

/// The link that names the image this process runs, which starts the reproducer.
const SELF_IMAGE: &str = "/proc/self/exe";
/// `RECIPE` mirrors the hosted `workspace` job's steps before receipt generation.
const RECIPE: [&str; 2] = [
    "exec timeout --kill-after=60s 453m bash scripts/rust-lane.sh workspace",
    "exec bash scripts/rust-lane.sh summary workspace",
];
/// The count of Cargo's jobs that the hosted workflow gives the lane's step, the one count at
/// which the lane holds its compilers to their bound.
const JOBS: (&str, &str) = ("CARGO_BUILD_JOBS", "2");
/// The count of test threads that the hosted workflow gives each of its jobs, under which the
/// lane's bounds are measured.
const THREADS: (&str, &str) = ("RUST_TEST_THREADS", "4");
/// Cargo's setting, beside [`TERM`], under which it prints the header of each test target in
/// its concise form, the executable's path: the lane judges its own listing and run by those
/// headers and the test names under them, which a caller's verbose or quiet Cargo words
/// otherwise or leaves out.
pub(super) const CONCISE: (&str, &str) = ("CARGO_TERM_VERBOSE", "false");
/// The lane's pins of the toolchains, which are values as the pins of the native install,
/// [`NATIVE`], are: the lane's script holds the install to its two versions and records its
/// two commits. The hosted workflow states them all, so the recipe gives the lane the judged
/// commit's own.
const TOOLCHAINS: [&str; 2] = ["STABLE", "NIGHTLY"];
/// The files of a workflow's step that the caller's environment may name. No child of the arm
/// inherits them, so a child writes none of the caller's files.
const STEP_FILES: [&str; 5] = [
    "GITHUB_STEP_SUMMARY",
    "GITHUB_OUTPUT",
    "GITHUB_ENV",
    "GITHUB_PATH",
    "GITHUB_STATE",
];
/// What a rerun's children do not inherit beside what [`inherited`] leaves out: the workflow run's id and
/// attempt, by which the reproducer names its run directory, and the stored lane run's
/// evidence.
const RUN_NAMES: [&str; 3] = ["GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "EVIDENCE"];
/// The run id each rerun is given, so that the reproducer's run directory is one plain name
/// under the artifacts directory beside the copy's worktree.
const RUN_ID: &str = "row";
/// The reproducer's option by which a rerun builds its target over the workspace's packages,
/// as the lane's steps build theirs under `test --locked --workspace`, and not over the one
/// package of the test, which is the reproducer's own default. Cargo gives a package the
/// features that the members of a selection ask of it, so the build of one package can leave
/// out code that a sibling turns on in the lane's run.
const SELECTION: &str = "--workspace";
/// The arrays of the lane's script that hold what the lane leaves out of its two builds of
/// library test targets, in the lane's order: the first build holds the kernel library's test
/// target, and the second, which finds that one built, the tools library's.
const LIBRARY_SELECTIONS: [&str; 2] = ["library", "tools_library"];
/// The words by which the lane's script builds a selection of library test targets, ahead of
/// the selection's exclusions, with the Cargo of the caller's search path in the place of
/// the lane's.
const LIBRARY_BUILD: [&str; 6] = [
    "cargo",
    "test",
    "--locked",
    "--workspace",
    "--no-run",
    "--lib",
];
/// The variable that each rerun's environment holds as `1`: under it a case of the product's
/// tests whose body cannot run on the host, a mount that the host refuses say, fails where
/// it passes without it, as in the lane's own rerun of its mount cases. A rerun that passes
/// a case without its body would report a surviving mutant that no check met.
const REQUIRE_BODY: &str = "KESTRIKE_REQUIRE_BODY";
/// The names by which Cargo takes the directory of a build's artifacts and the directory of
/// its intermediate units, where it also keeps the build's lock and the test executables a
/// rerun starts. Cargo places the second in the first only where neither this name nor a
/// `build.build-dir` of a configuration file gives it another place.
const BUILD_DIRECTORIES: [&str; 2] = ["CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"];
/// The names of the toolchain's home and of Cargo's, each with the directory of the caller's
/// home directory that holds it where the name is unset or empty. They name places of the
/// caller's host.
const HOMES: [(&str, &str); 2] = [("RUSTUP_HOME", ".rustup"), ("CARGO_HOME", ".cargo")];
/// The opening of each name by which Cargo takes a value of a profile from the environment,
/// as `CARGO_PROFILE_TEST_DEBUG_ASSERTIONS`: the dev profile's, the test profile's, whose
/// values Cargo takes over the dev profile's for a test build, and every other profile's.
const PROFILES: &str = "CARGO_PROFILE_";
/// The values of the dev profile that the lane's script exports for the builds of the
/// `workspace` job.
const PROFILE: [(&str, &str); 3] = [
    ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
    ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
    ("CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG", "line-tables-only"),
];
/// The most bytes of one stream of a rerun that the arm reads. A failure's lines stand far
/// below it.
const STREAM_LIMIT: u64 = 16 << 20;
/// The most lines of one stream that the arm hands to the reader of an expected failure text,
/// which holds a text for each line, and the most bytes of the line that a report takes from
/// the stream.
const LINE_BOUNDS: (usize, usize) = (200_000, 4_096);
/// The target by which the reproducer takes a package's library, and the one kind of a Cargo
/// target by which it finds that library's test executable among a build's artifacts: a
/// library of another crate type alone, an `rlib` or a `proc-macro` say, is none it reruns.
pub(super) const LIBRARY: &str = "lib";
/// The kinds of a Cargo target that are a library's. Cargo builds the unit tests of a library
/// of each kind, which a lane's run reports under the library's own name.
const LIBRARIES: [&str; 6] = ["lib", "rlib", "dylib", "cdylib", "staticlib", "proc-macro"];
/// The evidence file of the lane's `contract` step, which the lane runs behind its suite's
/// judgment.
const CONTRACT: &str = "contract.txt";
/// The evidence file of the lane's lab step, which the lane runs behind its `contract` step.
const LAB_LOG: &str = "lab-test.txt";

/// The arm of the job `workspace`.
pub(super) struct Workspace;

/// How a child of the arm ended: its exit status, or the signal recorded for this process
/// that stopped it.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Exit(i32),
    Signal(i32),
}

/// What the arm makes of the supervisor's outcome for a child.
#[derive(Debug, PartialEq, Eq)]
enum Held {
    /// The child's leader ran and is gone: it exited, or a signal stopped it and it was seen
    /// to be gone behind the stop. The arm reads the leader's end alone: this says nothing of
    /// another member of the leader's group, one that the stop's signal did not reach among
    /// them.
    Ended(Ended),
    /// No child ran: the spawn failed, or the supervisor refused the run ahead of it.
    Unstarted(String),
    /// The child was not seen to stop: the supervisor ended in a fault, as where the stop of
    /// the child's group failed, or it ended on a signal with the child's leader still
    /// running behind the stop, or in a state that cannot be read.
    Unconfirmed(String),
}

/// `held` reads the supervisor's outcome for a child, with `signal` as the signal recorded for
/// this process and `leader` as the state of the child's leader read behind the supervisor's
/// return, `None` where no child started. A spawn that failed and a refusal other than the
/// interruption stand ahead of any child. The supervisor returns an interruption behind its
/// stop of the child's group, and returns the same where that stop left the leader running:
/// the interruption shows that the child is gone only where the leader's state reads as
/// exited or reaped. A fault is every other end of the supervisor, a stop that failed among
/// them, and none of them shows that the child is gone.
fn held(
    outcome: Result<Supervised, Stop>,
    signal: Option<i32>,
    leader: Option<std::io::Result<Leader>>,
) -> Held {
    match outcome {
        Ok(Supervised::Exited(status)) => Held::Ended(Ended::Exit(status)),
        Ok(Supervised::Unstarted(error)) => Held::Unstarted(error.to_string()),
        Err(Stop::Refused { code, reason }) if code == INTERRUPTED => match leader {
            Some(Ok(Leader::Running)) => Held::Unconfirmed(format!(
                "{reason}, and its leader was still running behind the stop of its group"
            )),
            Some(Err(error)) => Held::Unconfirmed(format!(
                "{reason}, and the state of its leader cannot be read: {error}"
            )),
            _ => Held::Ended(Ended::Signal(signal.unwrap_or_default())),
        },
        Err(refused @ Stop::Refused { .. }) => Held::Unstarted(refused.to_string()),
        Err(fault @ Stop::Fault(_)) => Held::Unconfirmed(fault.to_string()),
    }
}

/// `settled` is the end of a child named `name` in `copy` as [`held`] read it: how the child
/// ended, a refusal for a child that did not run, and for a child that was not seen to stop a
/// refusal that names the copy, which is kept through [`Scratch::kept`].
fn settled(copy: &Scratch<'_>, name: &str, held: Held) -> Result<Ended, Fault> {
    match held {
        Held::Ended(ended) => Ok(ended),
        Held::Unstarted(why) => Err(refusal(format!("{name} did not run: {why}"))),
        Held::Unconfirmed(why) => Err(copy.kept(name, &why)),
    }
}

/// `child` runs `argv` in the worktree of `copy` as the leader of a session of its own with
/// `environ` and the temporary directory `tmp` beside the worktree, made for the caller alone
/// or standing as such a directory from an earlier child of the copy, by [`Scratch::made`],
/// its streams in the files
/// `<name>.stdout` and `<name>.stderr` beside the worktree, and stops its group at a signal
/// recorded for this process, one recorded ahead of its start among them. Each of the two
/// files is made here and new, and the supervisor, which truncates what stands at the path it
/// is given, is given the path of this process's own descriptor of each: a link or a second name
/// at either file's name, one that an earlier child left or one that is put there behind the
/// making, would else empty a file outside the copy. The temporary
/// directory is the copy's own, so what a child leaves there goes with the copy, and the
/// lane's evidence lies beside it and not below it. Behind a child that ended the copy is asked
/// whether it still stands as it was made, by [`Scratch::stands`], ahead of every later step.
///
/// # Errors
///
/// The temporary directory cannot be made, an entry stands at the name of a stream's file, or the child cannot start; and the refusal of [`Scratch::stands`]. Where the child was not
/// seen to stop, as [`held`] reads the supervisor's outcome and the state of the child's
/// leader behind it, the copy is kept, through [`Scratch::kept`], and the refusal names it.
fn child(
    copy: &Scratch<'_>,
    name: &str,
    argv: &[&OsStr],
    environ: &Environ,
) -> Result<Ended, Fault> {
    let argv: Vec<OsString> = argv.iter().map(OsString::from).collect();
    let made = |stream: &str| {
        let path = copy.beside(&format!("{name}.{stream}"));
        fs::File::create_new(&path).map_err(|error| Fault::system(&path, &error))
    };
    let streams = [made("stdout")?, made("stderr")?];
    let [stdout, stderr] = streams
        .each_ref()
        .map(|file| PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd())));
    let (tree, tmp) = (copy.tree(), copy.made("tmp")?);
    let mut environ = environ.clone();
    environ::set(&mut environ, "TMPDIR", tmp.into());
    let mut started = None;
    let outcome = supervised(
        &INTERRUPT,
        &argv,
        &stdout,
        &stderr,
        Some(&tree),
        &environ,
        &mut |child| started = Some(child.id()),
    );
    let leader = started.map(process::leader);
    let ended = settled(copy, name, held(outcome, INTERRUPT.recorded(), leader))?;
    copy.stands()?;
    Ok(ended)
}

/// One test of a selection as the reproducer takes it.
#[derive(Clone, Copy)]
pub(super) struct Rerun<'a> {
    pub package: &'a str,
    /// The word by which the reproducer takes the target; of a record's test ahead of
    /// [`worded`], the name the declared inventory holds for the target, its test executable's.
    pub target: &'a str,
    pub test: &'a str,
}

/// `tests` is each test of the run's selection with the package and the target the reproducer
/// takes it by: the judge's own for a selection of exact tests, and for a record each of its
/// tests under the one required target of the declared test inventory that lists it, by the
/// name the inventory holds for that target, its test executable's, which [`worded`] turns
/// into the reproducer's word. The declared inventory holds, beside the tests the committed
/// file lists, the ones it derives from the catalog.
fn tests<'a>(run: &Run<'a>) -> Result<Vec<Rerun<'a>>, Fault> {
    let id = match &run.judge.selection {
        Selection::Record(id) => *id,
        Selection::Exact {
            package,
            target,
            tests,
        } => {
            let (package, target) = (*package, *target);
            let named = tests.iter().map(|test| Rerun {
                package,
                target,
                test,
            });
            return Ok(named.collect());
        }
    };
    let listed = |value: Option<&'a Value>| match value {
        Some(Value::Object(members)) => members.iter().collect(),
        _ => Vec::new(),
    };
    let held = |value: &'a Value, name: &str| match value {
        Value::Object(members) => members.get(name),
        _ => None,
    };
    let mut targets = Vec::new();
    for (package, entry) in listed(held(&run.checkout.inventory, "ordinary")) {
        for (target, listing) in listed(held(entry, "required")) {
            targets.push((package, target, texts(held(listing, "tests"))));
        }
    }
    let own = record(&run.checkout.catalog, id)?;
    let own = own.and_then(|own| texts(held(own, "tests")));
    let mut resolved = Vec::new();
    for test in own.unwrap_or_default() {
        let lists = |ids: &Option<Vec<&str>>| ids.as_ref().is_some_and(|ids| ids.contains(&test));
        let found = targets.iter().filter(|(.., ids)| lists(ids));
        let found: Vec<_> = found.collect();
        let [(package, target, _)] = found[..] else {
            let count = found.len();
            return Err(refusal(format!(
                "{count} required targets of {INVENTORY} list the test {test}, not one"
            )));
        };
        let (Some(package), Some(target)) = (package.to_str(), target.to_str()) else {
            return Err(refusal(format!(
                "the target that lists {test} is named in no UTF-8"
            )));
        };
        resolved.push(Rerun {
            package,
            target,
            test,
        });
    }
    Ok(resolved)
}

/// `selected` is the [`tests`] of the run's selection where a mutant run can rest on them.
///
/// # Errors
///
/// The selection holds no test to rerun, as a record of controls alone does, so that every
/// test passing would say nothing of the mutant; or the row's expected text is part of a
/// selected test's id, which each line that names the failed test holds, so that the row's own
/// check would not be what rejects. The reproducer refuses such a text alike.
fn selected<'a>(run: &Run<'a>) -> Result<Vec<Rerun<'a>>, Fault> {
    rerunnable(run, tests(run)?)
}

pub(super) fn rerunnable<'a>(
    run: &Run<'_>,
    tests: Vec<Rerun<'a>>,
) -> Result<Vec<Rerun<'a>>, Fault> {
    if tests.is_empty() {
        return Err(refusal(format!(
            "the selection {} holds no test to rerun, so no run of it rejects a mutant",
            run.judge.subject()
        )));
    }
    match tests
        .iter()
        .find(|rerun| rerun.test.contains(run.mutant.expect))
    {
        None => Ok(tests),
        Some(rerun) => Err(refusal(format!(
            "the row's expected text is part of the id of the test {}, which each line that names the failed test holds",
            rerun.test
        ))),
    }
}

/// `run_directory` is the name of the one run directory of the reproducer under `artifacts`.
///
/// # Errors
///
/// `artifacts` is no directory, a link to one among what is none, or holds no single run
/// directory.
fn run_directory(artifacts: &Path) -> Result<OsString, Fault> {
    let unread = |error: std::io::Error| Fault::system(artifacts, &error);
    let held = fs::symlink_metadata(artifacts).map_err(unread)?;
    if !held.is_dir() {
        let artifacts = artifacts.display();
        return Err(refusal(format!(
            "{artifacts} is no directory, so it holds no run of the reproducer"
        )));
    }
    let mut runs = fs::read_dir(artifacts).map_err(unread)?;
    let (Some(Ok(run)), None) = (runs.next(), runs.next()) else {
        let artifacts = artifacts.display();
        return Err(refusal(format!(
            "{artifacts} holds no single run of the reproducer"
        )));
    };
    Ok(run.file_name())
}

/// `stream` is the text of the stream `stream` of the one attempt in the run directory `run`
/// under `artifacts`, read as the reproducer's own reader takes it, by the stream's name,
/// through the verifier's bounded reader, by its name below `artifacts` with no link followed,
/// the run directory's own name among the names that are no link. The text is parted once, as
/// the parser of test outcomes parts a run, by [`Text::line_ranges`]: each line of that
/// parser, with one line feed behind it, so that a line feed is the text's one line break. A
/// carriage return, with its line feed or alone, a vertical tab, a form feed, a next-line
/// character and each separator at which that parser ends a line are line breaks alike.
/// [`failed`] reads its outcome lines and [`stored`] searches the test's own lines in this
/// one parting, and of one read of the standard output, by [`Attempt::read`], so a line of
/// the harness is the same line to both; the standard error is parted and bounded alike.
///
/// # Errors
///
/// The stream is no regular file, stands behind a link, or holds more than [`STREAM_LIMIT`]
/// bytes or, by that parser's line breaks, more lines than the first of [`LINE_BOUNDS`]: such
/// a stream is no output the arm reads, and the run leaves no receipt.
fn stream(artifacts: &Path, run: &OsStr, stream: &str) -> Result<String, Fault> {
    let name = Path::new(run).join(format!("attempt-1.{stream}"));
    let output = read_once(artifacts, &name, STREAM_LIMIT)?;
    let output = Text::from(String::from_utf8_lossy(&output).into_owned());
    let most = LINE_BOUNDS.0;
    if output.line_ranges().count() > most {
        let name = name.display();
        return Err(refusal(format!("{name}: it holds more than {most} lines")));
    }
    let mut parted = String::with_capacity(output.as_bytes().len() + 1);
    for line in output.line_ranges() {
        parted.push_str(&String::from_utf8_lossy(&output.as_bytes()[line]));
        parted.push('\n');
    }
    Ok(parted)
}

/// The one attempt of a rerun as the arm reads it: the artifacts directory, the name of its
/// one run directory and the attempt's standard output, each read once. The two checks of a
/// failed attempt, [`failed`] and [`stored`], take this one reading, so a file that changes
/// between them gives them no two outputs to judge.
struct Attempt<'a> {
    artifacts: &'a Path,
    run: OsString,
    output: String,
}

impl<'a> Attempt<'a> {
    /// `read` resolves the one run directory under `artifacts` and reads the attempt's
    /// standard output there.
    ///
    /// # Errors
    ///
    /// The refusals of [`run_directory`] and of [`stream`].
    fn read(artifacts: &'a Path) -> Result<Self, Fault> {
        let run = run_directory(artifacts)?;
        let output = stream(artifacts, &run, STREAMS[0])?;
        Ok(Self {
            artifacts,
            run,
            output,
        })
    }
}

/// `failed` holds a failed attempt, as `attempt` read it, to the selected test: the attempt's
/// standard output, read by the parser of test outcomes by which the reproducer reads a
/// passed attempt, reports `test` as failed once, no other test as failed, and `test` as
/// passed in no line, under one summary line that counts one failed test, and `test` as
/// ignored in no line: a test reported as ignored did not run. The reproducer's exit states a failed attempt by the failed count of
/// the output's one summary line, whichever test failed, and holds the exact id for a passed
/// attempt alone. A target with a harness of its own can run another test beside the selected
/// one, so its failed attempt is the selected test's failure only where the outcomes say so.
/// The names and the count are two readings of one output, which can disagree: a count of two
/// beside one name leaves a failure that no line names. So can the counts of the tests that
/// passed and that were ignored: a count there beside fewer names leaves a test that ran, or
/// was listed, beside the selected one and that no line names, whose lines the search for
/// the row's text does not tell from the selected test's. The output is within the arm's bound
/// of lines by that parser's line breaks, which [`stream`] holds it to.
/// The guard accepts more passed or ignored names than the summary counts, because a test
/// can print an outcome line; [`beside`] reports the name on that line as another test. The
/// guard compares totals, so a printed line can offset a counted test that has no outcome
/// line.
///
/// # Errors
///
/// An output that the parser refuses; and an
/// output that reports another test as failed, or `test` as failed not once, as passed or as
/// ignored. Exactly one summary line must report exactly one failed test. The run rejects
/// output when the reported passed or ignored count exceeds the number of named tests with
/// the matching status. The refusal names the selected test and what the output reports,
/// and the run ends without a receipt.
fn failed(attempt: &Attempt<'_>, test: &str) -> Result<(), Fault> {
    let output = Text::from(attempt.output.as_str());
    let unparsed = |error: selector::Error| {
        refusal(format!(
            "the rerun of {test} ended as a failed attempt whose output does not read as test outcomes: {error}"
        ))
    };
    let parsed = parse_summaries(&output).map_err(unparsed)?;
    let named = |of: fn(&Summary) -> &[String]| {
        let names = parsed.iter().flat_map(|(_, counts)| of(counts));
        names.map(String::as_str).collect::<Vec<_>>()
    };
    let (failures, passes) = (named(Summary::failed_names), named(Summary::ok));
    let ignored = named(Summary::ignored_names).contains(&test);
    let alone = failures == [test] && !passes.contains(&test) && !ignored;
    let lines: usize = parsed.iter().map(|(_, counts)| counts.lines()).sum();
    let counted = parsed.iter().map(|(_, counts)| counts.failed().to_string());
    let counted: Vec<String> = counted.collect();
    // The counts of the one summary line that the output holds, less a count of none.
    let stated = |of: fn(&Summary) -> &Integer| {
        let counts = parsed.iter().map(|(_, counts)| of(counts).to_string());
        counts.filter(|count| count != "0").collect::<Vec<_>>()
    };
    // Test output can contain outcome lines that [`beside`] counts as additional test names.
    let covered = |stated: &[String], named: usize| {
        let within = |count: &String| count.parse::<usize>().is_ok_and(|count| count <= named);
        stated.iter().all(within)
    };
    if alone && lines == 1 && counted == ["1"] {
        // A test that the summary counts as passed or ignored and no line names ran, or was
        // listed, beside the selected one, and no rule tells its lines from the selected
        // test's: the search for the row's text would read them as the one test's own.
        let (passed, ignored) = (stated(Summary::passed), stated(Summary::ignored));
        let skipped = named(Summary::ignored_names).len();
        if covered(&passed, passes.len()) && covered(&ignored, skipped) {
            return Ok(());
        }
        let shown = |stated: &[String]| match stated {
            [] => "0".to_owned(),
            stated => stated.join(" and "),
        };
        return Err(refusal(format!(
            "the rerun of {test} ended as a failed attempt whose output counts {} passed and {} ignored tests beside the {} and {skipped} that it names: a test that the count holds and no line names is not told from the selected test, so the failure's lines are not shown to be its own",
            shown(&passed),
            shown(&ignored),
            passes.len()
        )));
    }
    if alone {
        return Err(refusal(format!(
            "the rerun of {test} ended as a failed attempt whose output counts {} failed tests in {lines} summary lines, beside the one test it names as failed: the count and the names do not agree, so the failure is not shown to be the selected test's alone",
            counted.join(" and ")
        )));
    }
    let listed = |names: &[&str]| match names {
        [] => "no test".to_owned(),
        [first, second, third, rest @ ..] if !rest.is_empty() => {
            format!("{first}, {second}, {third} and {} more", rest.len())
        }
        names => names.join(", "),
    };
    let skipped = match ignored {
        true => format!(", and {test} as ignored"),
        false => String::new(),
    };
    Err(refusal(format!(
        "the rerun of {test} ended as a failed attempt whose output reports {} as failed and {} as passed{skipped}: the selected test is not the one test that failed, so the failure is not shown to be its own",
        listed(&failures),
        listed(&passes)
    )))
}

/// `beside` is each test other than `test` that `output`, a stream of an attempt,
/// reports as passed, failed or ignored, by the parser of test outcomes that [`failed`] reads
/// the attempt's standard output with; an output that parser refuses names none.
fn beside(output: &str, test: &str) -> Vec<String> {
    let parsed = parse_summaries(&Text::from(output)).unwrap_or_default();
    let names = parsed.iter().flat_map(|(_, counts)| {
        [counts.ok(), counts.failed_names(), counts.ignored_names()].concat()
    });
    names.filter(|name| name != test).collect()
}

/// `own` is `output`, a stream of an attempt that reports the tests `others` beside `test`,
/// with each line emptied that is not shown to be the selected test's. The lines kept are
/// those of the one block of `test`: from the header that libtest writes ahead of the
/// captured output of `test` up to the header of one of `others`, the run's summary line, a
/// target's header or the stream's end, where
/// the stream holds that header in one line. A stream that holds it in no line, as the
/// standard error does and the output of a harness that captures nothing, or in more than
/// one, shows no one block, and each of its lines is emptied: a line under no header is one
/// that either test can have printed. Of the lines of the block, each is emptied that the
/// parser of test outcomes
/// gives a test other than `test`, read by that parser's own rules, through [`Line::read`]
/// on the line less the white space at its ends: the line that states such a test's outcome,
/// with or without the note of a test that should panic or of a documentation test; the line
/// that starts such a test; and each line behind that start up to the next line at which the
/// parser ends a started test (an outcome line, a start, a target's header, a summary line),
/// a lone verdict among them, or up to the header of a test's captured output, behind which
/// the lines are that header's test's.
///
/// What is still kept: each line of the block, whoever printed it. A test other than `test`
/// that prints the header of `test` itself, in a stream that holds that header in no other
/// line, opens the block with it, and its lines behind that header count; and a harness that
/// writes another test's lines behind the header of `test`, in none of the parser's forms and
/// ahead of no header of that test, gives them to the block.
fn own(output: &str, test: &str, others: &[String]) -> String {
    let heads = |line: &str, test: &str| heads(line.as_bytes(), test.as_bytes());
    let headers = output.split('\n').filter(|line| heads(line, test));
    let one = headers.count() == 1;
    let mut inside = false;
    // The test that the parser holds as started behind the lines read so far.
    let mut started: Option<&str> = None;
    let lines = output.split('\n').map(|line| {
        let opens = heads(line, test);
        let left = others.iter().any(|other| heads(line, other));
        inside = one && (inside || opens) && !left;
        // The header of a test's captured output ends the lines of a test that the output
        // started ahead of it: the lines behind the header are the header's test's.
        if opens || left {
            started = None;
        }
        let named = match Line::read(strip_str(line), started.is_some()) {
            Line::Outcome(name, _) => {
                started = None;
                Some(name)
            }
            Line::Start(name) => {
                started = Some(name);
                started
            }
            Line::Header(_) | Line::Summary => {
                // The run's summary and the next target's header end the block: a line that
                // the run prints behind them is none of the selected test's captured output.
                started = None;
                inside = false;
                None
            }
            Line::Verdict(_) | Line::Passed | Line::Marker => started,
        };
        if inside && named.is_none_or(|named| named == test) {
            line
        } else {
            ""
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// `stored` is the line of a failed test's stored output, as `attempt` read it, that holds `expect` outside the lines the harness prints around a failure, as
/// the report publishes it beside the detail: with the worktree's own path cut from it and the white space at
/// its ends. A line that holds the text only through what the report leaves out is none, and
/// so is one that holds it only across the place of that cut, where the parts beside the
/// worktree's path spell it together: the text stands whole in a part the report keeps, so a
/// report that names a rejection holds the row's text as the test printed it. `None` where no
/// such line holds the text. A line is one of the parting of [`stream`], the outcome
/// parser's own, in both streams. Where the attempt reports the selected test alone, every line of
/// each stream is searched; where a stream read so far reports another test beside it, by
/// [`beside`], the lines
/// of [`own`] alone are: the one block that the header of the selected test's captured
/// output opens. A line of the standard error then counts in no case that libtest writes,
/// which sends its headers to the standard output. The standard output is the one that `attempt` holds, the reading
/// that [`failed`] judged, and the standard error is read by [`stream`] only where the
/// standard output holds no such line: through the
/// verifier's bounded reader, by its name with no link followed and no wait for a writer.
/// Those three hold for the arm's own reads alone: ahead of the arm, the reproducer has read
/// the attempt's standard output whole, by its path.
///
/// # Errors
///
/// The refusal of [`stream`] for the standard error; the line that holds the row's text
/// is longer than the second of [`LINE_BOUNDS`]: such a line is none a report holds; that
/// line names a place outside the copy, by [`absolute`] of each part of it between two
/// control characters, which a second run of the row would hold under another name: a report
/// holds such a line no more than a key holds such a detail; or, in
/// an attempt that reports another test, the text stands in a stream outside the lines of
/// [`own`] alone, where it is not shown to be the selected test's: the refusal names the
/// selected test and says that the text stands outside its block. The
/// run leaves no receipt.
fn stored(
    attempt: &Attempt<'_>,
    tree: &Path,
    test: &str,
    expect: &str,
) -> Result<Option<String>, Fault> {
    let longest = LINE_BOUNDS.1;
    let found = |output: &str, name: &str| {
        // The parser of test outcomes reads a line less the white space at its ends and takes
        // an outcome with a note of the test's kind or with a text behind its verdict, and
        // the reader of the lines around a failure knows an outcome line at a line's first
        // byte alone, in fewer forms. On the standard output, where the harness writes its
        // outcomes, each line that the parser takes as the selected test's outcome is the
        // harness's own, by which the attempt's failure was judged, and is emptied ahead of
        // the search; another test's outcome line is left to [`own`] and to the refusal of a
        // text outside the block.
        let judged = |line: &&str| {
            let read = Line::read(strip_str(line), false);
            matches!(read, Line::Outcome(named, _) if named == test)
        };
        let lines = output.split('\n');
        let lines = lines.map(|line| match name == STREAMS[0] && judged(&line) {
            true => "",
            false => line,
        });
        let output = lines.collect::<Vec<_>>().join("\n");
        let kept = unframed(output.as_bytes(), &Text::from(test), name);
        let holds = |line: &&[u8]| {
            line.windows(expect.len())
                .any(|part| part == expect.as_bytes())
        };
        let published = |line: &[u8]| {
            let line = String::from_utf8_lossy(line);
            let copy = format!("{}/", tree.display());
            let kept: Vec<&str> = line.split(copy.as_str()).collect();
            let stands = kept.iter().any(|part| part.contains(expect));
            let line = kept.concat();
            let line = line.trim();
            (stands && line.contains(expect)).then(|| line.to_owned())
        };
        let lines = kept.as_bytes().split(|byte| *byte == b'\n');
        lines.filter(holds).find_map(published)
    };
    let mut others = Vec::new();
    for name in STREAMS {
        let errors = match name == STREAMS[0] {
            true => None,
            false => Some(stream(attempt.artifacts, &attempt.run, name)?),
        };
        let output = errors.as_deref().unwrap_or(&attempt.output);
        others.extend(beside(output, test));
        let own = (!others.is_empty()).then(|| own(output, test, &others));
        match found(own.as_deref().unwrap_or(output), name) {
            Some(line) if line.len() > longest => {
                return Err(refusal(format!(
                    "the line of {test} that holds the row's expected text is longer than {longest} bytes, which no report holds"
                )));
            }
            Some(line) if line.split(char::is_control).any(absolute) => {
                return Err(refusal(format!(
                    "no receipt's key holds an absolute path, and the report of a rejection holds none beside it, as the line of {test} that holds the row's expected text does: {line}"
                )));
            }
            Some(line) => return Ok(Some(line)),
            None if own.is_some() && found(output, name).is_some() => {
                return Err(refusal(format!(
                    "the row's expected text stands in the {name} of the rerun of {test} outside that test's own block, the lines behind the one header of its captured output, in an attempt that reports {} beside it: it is not shown to be the selected test's own",
                    others.join(", ")
                )));
            }
            None => {}
        }
    }
    Ok(None)
}

/// `inherited` is the caller's environment as each child of the arm inherits it: `environ`
/// without [`STEP_FILES`], without [`STARTUP_FILES`], without [`LOCKFILE_PATH`], the variable
/// by which a caller gives Cargo a lock file outside the copy, which the tool's plant
/// runner takes out of its builds' environment alike; without the caller's directory of a
/// build's intermediate units, the second of [`BUILD_DIRECTORIES`], under which a child's
/// Cargo would compile the copy, and start its test executables, outside the copy; and
/// without each variable whose name opens with [`PROFILES`], the whole family by which a
/// caller's environment sets a value of a Cargo profile. A value of the test profile decides
/// a test build over the dev profile's, so a caller's `CARGO_PROFILE_TEST_DEBUG_ASSERTIONS`
/// would build a rerun without the assertions that the lane builds with, whatever the dev
/// profile holds, and a compiled check that is off can change what the rerun of a mutant
/// answers. Behind the removal the lane's script exports its own three values, and [`built`]
/// sets the same three for a rerun. The
/// function takes those variables out and reads no Cargo configuration file: a profile that
/// such a file states, the compiler's flags and a compiler wrapper are no variables of that
/// family and stay as the caller's host has them. The lane's
/// steps run under what it returns, behind [`unlocked`], which refuses a configuration in
/// effect at the worktree's top that names a lock file; the command's own two children hold both names again,
/// set to their copy's places by [`children`]. A home of
/// [`HOMES`] that the caller names by a relative path is joined behind the directory this
/// process runs in, the caller's: a child starts in its copy's worktree, where the path as
/// written would name a place inside the copy and not the caller's install.
///
/// # Errors
///
/// The caller names a home by a relative path and the working directory cannot be read.
pub(super) fn inherited(environ: &Environ) -> Result<Environ, Fault> {
    let mut inherited = environ.clone();
    inherited.retain(|(name, _)| !name.as_encoded_bytes().starts_with(PROFILES.as_bytes()));
    let names = STEP_FILES.iter().chain(&STARTUP_FILES);
    for name in names.chain([&LOCKFILE_PATH, &BUILD_DIRECTORIES[1]]) {
        environ::remove(&mut inherited, name);
    }
    for (name, _) in HOMES {
        let relative = |home: &&OsString| !home.is_empty() && Path::new(home).is_relative();
        if let Some(home) = environ::get(environ, name).filter(relative) {
            let here = std::env::current_dir().map_err(|error| {
                refusal(format!(
                    "{name} is a relative path, and the working directory it starts from cannot be read: {error}"
                ))
            })?;
            environ::set(&mut inherited, name, here.join(home).into());
        }
    }
    Ok(inherited)
}

/// `unlocked` refuses a lane's run in the worktree of `copy` where the Cargo configuration in
/// effect there under `environ` names a lock file, and where it cannot be read. The table is
/// the one that `cargo config get` gives for the directory, read by the tool's bounded reader
/// of the merged configuration under the toolchain that `environ` holds as `STABLE`, the
/// lane's own Cargo: the files of the directories above the worktree and of the Cargo home.
/// The lane's steps hold no lock file's path in their environment, by [`inherited`], and are
/// given none: a path set there would reach every Cargo that the steps and their tests
/// start. Two entries of the configuration in effect at the worktree's top are read, by
/// which the lane would resolve
/// from another lock file than the judged commit's: a `resolver.lockfile-path`, which the
/// lane's Cargo reads itself, and an entry of the `env` table under [`LOCKFILE_PATH`],
/// Cargo's name for that path in the environment, which Cargo sets for its build scripts and
/// for the processes it runs, so that a Cargo started there resolves from it. The entry of
/// the `env` table is refused by its presence, as a string or as a table with a value,
/// whatever path or text it holds. The run ends ahead of the lane's first step.
///
/// What still runs: a configuration whose `env` table holds other entries, which are not
/// read. A Cargo that a process of the lane starts in a directory below the top, a member's
/// say, reads that directory's configuration as well, which the probe at the top does not
/// read, and a lock file's path that such a process sets itself is not read either.
///
/// # Errors
///
/// Cargo's configuration is not read, or the copy does not stand behind the Cargo that reads it,
/// by [`Scratch::config`]; its `resolver` table
/// names a lock file or is no table; or its `env` table holds an entry under
/// [`LOCKFILE_PATH`] or is no table. A refusal names its ground and no value of the
/// configuration.
pub(super) fn unlocked(environ: &Environ, copy: &Scratch<'_>) -> Result<(), Fault> {
    let ruled = "no lock file outside the copy is ruled out";
    let config = copy.config(environ, LIMIT, "no lane run", ruled)?;
    let named = match config.get("resolver") {
        None => false,
        Some(Value::Object(resolver)) => resolver.get("lockfile-path").is_some(),
        Some(_) => true,
    };
    if named {
        return Err(refusal(
            "no lane run: a Cargo configuration file in effect for the scratch copy names a lock file, as resolver.lockfile-path, and the lane resolves from the judged commit's own; take that entry out of the configuration of the Cargo home or of the directory above the temporary directory that holds it".to_owned(),
        ));
    }
    match config.get("env") {
        None => Ok(()),
        Some(Value::Object(env)) if env.get(LOCKFILE_PATH).is_none() => Ok(()),
        Some(Value::Object(_)) => Err(refusal(format!(
            "no lane run: a Cargo configuration file in effect for the scratch copy names a lock file, as env.{LOCKFILE_PATH}, which Cargo sets for each process it starts, and the lane resolves from the judged commit's own; take that entry out of the configuration file that holds it"
        ))),
        Some(_) => Err(refusal(
            "no lane run: the env table of the Cargo configuration in effect for the scratch copy reads as no table, so no entry of it that names a lock file is ruled out".to_owned(),
        )),
    }
}

/// `children` is the environment of a mutant run's children in `copy`: what each child of the
/// arm inherits of `caller`, by [`inherited`], with each of [`BUILD_DIRECTORIES`] naming one directory
/// beside the copy's worktree, which [`given`] makes, [`LOCKFILE_PATH`] naming the lock file of the copy's worktree,
/// the one beside the workspace's manifest and no nested workspace's, the lane's compiler and profile, by [`built`] over `workflow`, the judged
/// commit's, and
/// without the caller's run names and evidence. The two children that hold it, the reading
/// of the package's targets and the reproducer, so resolve under `--locked` from the lock
/// file of their copy, over a lock file that a Cargo configuration file names. The
/// reproducer hands its environment to the test executable: a selected test that starts
/// Cargo on another workspace has that Cargo resolve from the copy's lock file as well, and
/// fails under `--locked`.
///
/// The two children run under a home directory of their copy's own: `HOME` names the
/// directory `home` beside the copy's worktree, which [`Scratch::fresh`] makes here for the
/// caller alone and which goes with the copy. What a child or a selected test writes below
/// its home directory, a state directory or a cache say, so stands beside the copy and not
/// in the caller's home. The homes of the toolchain manager and of Cargo stay the caller's,
/// by [`housed`], so both read the caller's installs. The home is a place for a test that
/// writes where its `HOME` sends it, and no bound on a test's writes: a test that takes its
/// home from the user database, that follows another variable of the caller's that names a
/// place, an XDG base directory say, or that names a path itself writes there.
///
/// # Errors
///
/// The refusals of [`inherited`] and of [`built`]; and an entry stands at the home's name
/// beside the worktree, or the directory cannot be made.
fn children(caller: &Environ, workflow: &str, copy: &Scratch<'_>) -> Result<Environ, Fault> {
    let mut environ = inherited(caller)?;
    housed(&mut environ, caller, &copy.fresh("home")?);
    for name in BUILD_DIRECTORIES {
        environ::set(&mut environ, name, copy.beside("target").into());
    }
    environ::set(&mut environ, LOCKFILE_PATH, copy.tree().join(LOCK).into());
    built(&mut environ, workflow)?;
    for name in RUN_NAMES {
        environ::remove(&mut environ, name);
    }
    Ok(environ)
}

/// `given` holds the two directories beside the worktree that [`children`] names to a child, the
/// home and the build directory, each to a directory of the caller's alone, by
/// [`Scratch::made`], which makes the build directory ahead of the first child that is given
/// it: an earlier child of the copy can leave a link or another entry at either name, below which
/// the next one would write outside the copy. The name alone is held: a link that a child leaves
/// below one of the two directories is not looked for, and a later child writes through it.
///
/// # Errors
///
/// The refusals of [`Scratch::made`].
fn given(copy: &Scratch<'_>) -> Result<(), Fault> {
    copy.made("home")?;
    copy.made("target").map(drop)
}

/// `listing` asks Cargo, in the worktree of `copy`, for the packages of the judged commit
/// with their targets, and returns Cargo's metadata of them, or how a signal interrupted the
/// reading. The Cargo is the one on the caller's search path, under the environment of
/// [`children`]: the workflow's toolchain binds it only where rustup starts it, as [`built`]
/// states.
///
/// # Errors
///
/// Cargo does not start, exits other than 0 or prints no JSON, and the faults of the read of
/// what it printed, among them the crash of [`metadata`] for a parse that finds no room; and
/// the refusals of [`workflow`], of [`children`] and of [`given`].
pub(super) fn listing(run: &Run<'_>, copy: &Scratch<'_>) -> Result<Result<Value, String>, Fault> {
    let argv = ["cargo", "metadata", "--format-version", "1", "--no-deps"].map(OsStr::new);
    let environ = children(run.environ, &workflow(run)?, copy)?;
    given(copy)?;
    let status = match child(copy, "metadata", &argv, &environ)? {
        Ended::Signal(signal) => {
            let reading = "the reading of the package's targets";
            return Ok(Err(format!("signal {signal} stopped {reading}")));
        }
        Ended::Exit(status) => status,
    };
    let unlisted = |why: &dyn std::fmt::Display| {
        refusal(format!(
            "cargo metadata lists no packages of the judged commit: {why}"
        ))
    };
    if status != 0 {
        return Err(unlisted(&format!("exit {status}")));
    }
    let tree = copy.tree();
    let beside = tree.parent().unwrap_or(&tree);
    let printed = read_once(beside, "metadata.stdout", STREAM_LIMIT)?;
    let parsed = metadata(&printed)?;
    parsed.map(Ok).map_err(|error| unlisted(&error))
}

/// `surveyed` is [`listing`] in a scratch copy of its own, of which a plan reads where a target
/// stands. The copy is dropped behind the reading, so it is held to the judged commit first, by
/// [`Scratch::unchanged`]: a target that another commit, or a file that a child changed, places
/// elsewhere is none of the commit that the plan is of. A signal recorded by the time that the
/// comparison fails is the inner `Err`, with the failure behind it: a terminal's signal reaches the
/// comparison's Git as well.
///
/// # Errors
///
/// The refusals of [`Scratch::within`], of [`listing`] and of [`Scratch::unchanged`].
pub(super) fn surveyed(run: &Run<'_>) -> Result<Result<Value, String>, Fault> {
    Scratch::within(run.top, run.environ, run.commit, |copy| {
        let listed = listing(run, copy)?;
        if listed.is_ok()
            && let Err(fault) = copy.unchanged()
        {
            let stopped = "stopped the comparison of the plan's copy with the judged commit";
            return match INTERRUPT.recorded() {
                Some(signal) => Ok(Err(format!(
                    "signal {signal} {stopped}: {}",
                    fault.reason()
                ))),
                None => Err(fault),
            };
        }
        Ok(listed)
    })
}

/// `metadata` parses what Cargo printed for its metadata, with each byte sequence that is no
/// UTF-8 read as U+FFFD. The inner error is the parser's refusal of the text.
///
/// # Errors
///
/// `metadata` returns the crash `cargo metadata printed an output whose read found no room:
/// <n> more bytes do not fit in memory` for a parse that the allocator refuses a reservation:
/// such a read says nothing of the packages, so it is no listing that holds none.
fn metadata(printed: &[u8]) -> Result<Result<Value, json::Error>, Fault> {
    json::try_parse(&String::from_utf8_lossy(printed)).map_err(|unfit| {
        let room = "cargo metadata printed an output whose read found no room: ";
        Fault::no_room("Crash", format!("{room}{unfit}"))
    })
}

/// The targets of one package that Cargo tests, each as its name and its kinds.
type Tested = Vec<(String, Vec<String>)>;

/// `members` is each package of `listing`, Cargo's metadata of the judged commit's packages,
/// by its name, with each target of it that Cargo tests, as the target's name and its kinds.
/// A target that the metadata states with `test` as `false` has no test executable, so a
/// lane's run reports nothing of it, and it is left out.
fn members(listing: &Value) -> Vec<(String, Tested)> {
    let held = |value: &Value, name: &str| match value {
        Value::Object(members) => members.get(name).cloned(),
        _ => None,
    };
    let named = |value: &Value| match held(value, "name") {
        Some(Value::String(name)) => name.to_str().map(str::to_owned),
        _ => None,
    };
    let listed = |value: Option<Value>| match value {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    };
    let kinds = |target: &Value| {
        let kinds = held(target, "kind");
        let kinds = texts(kinds.as_ref()).unwrap_or_default();
        kinds.into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    let tested = |target: &&Value| held(target, "test") != Some(Value::Bool(false));
    let target = |target: &Value| Some((named(target)?, kinds(target)));
    let targets = |package: &Value| {
        let targets = listed(held(package, "targets"));
        targets.iter().filter(tested).filter_map(target).collect()
    };
    let packages = listed(held(listing, "packages"));
    let member = |package: &Value| Some((named(package)?, targets(package)));
    packages.iter().filter_map(member).collect()
}

/// `targets` is each target of `package` that Cargo tests, by [`members`] of `listing`, and
/// `None` for a package the metadata lacks.
fn targets(listing: &Value, package: &str) -> Option<Tested> {
    let own = |(name, _): &(String, _)| name == package;
    members(listing).into_iter().find(own).map(|(_, held)| held)
}

/// `borne` is the name under which a lane's run reports the outcomes of the judge's `target`
/// of `package`, by `listing`, Cargo's metadata of the judged commit's packages: the name of
/// the target's test executable, which is the target's own name with `_` for each `-`. A
/// judge's [`LIBRARY`] is the package's library target, of any kind of [`LIBRARIES`], under
/// that library's own name, and every other word the package's target of that literal name,
/// as Cargo takes a target.
///
/// # Errors
///
/// The judged commit's package holds no such target that Cargo tests, where the refusal names what it holds;
/// or the judge names, as another target than the library, the library's own name: a run
/// names a target by its executable alone and does not tell the two apart; or the target the
/// judge names is one of two or more tested targets of the package whose executables bear
/// one name, a library beside a binary or an integration test of its name among them: the
/// run holds their outcomes as one target's, so a name that passed in one would credit a
/// row of the other; or a tested target of another package of the listing, a member of the
/// judged commit's workspace, bears the executable's name as well: a run names an executable
/// with no package, so a name that passed in that package's target, where the judge's own is
/// not built, would credit the row.
pub(super) fn borne(listing: &Value, package: &str, target: &str) -> Result<String, Fault> {
    let unborne = |why: String| {
        refusal(format!(
            "the lane's run names no one target for the judge's {package} {target}: {why}"
        ))
    };
    let members = members(listing);
    let Some((_, targets)) = members.iter().find(|(name, _)| name == package) else {
        let why = format!("cargo metadata lists no package {package} of the judged commit");
        return Err(unborne(why));
    };
    let library = |(_, kinds): &&(String, Vec<String>)| {
        kinds.iter().any(|kind| LIBRARIES.contains(&kind.as_str()))
    };
    let library = targets.iter().find(library);
    let library = library.map(|(name, _)| name.replace('-', "_"));
    let own = target.replace('-', "_");
    let found = match target {
        LIBRARY => library,
        _ if library.as_ref() == Some(&own) => {
            let why = "a run tells no target of the library's own name from the library, which a judge names as lib";
            return Err(unborne(why.to_owned()));
        }
        _ => targets
            .iter()
            .any(|(name, _)| name == target)
            .then_some(own),
    };
    let bears = |own: &String| {
        let same = targets
            .iter()
            .filter(|(name, _)| name.replace('-', "_") == *own);
        same.count() > 1
    };
    if let Some(own) = found.as_ref().filter(|own| bears(own)) {
        return Err(unborne(format!(
            "the package holds more than one tested target whose executable bears the name {own}, and a run holds their outcomes as one target's; a target that the manifest states with test = false runs no executable and is not counted"
        )));
    }
    let elsewhere = |own: &String| {
        let bears = |(name, _): &(String, Vec<String>)| name.replace('-', "_") == *own;
        let other = |(name, held): &&(String, Tested)| name != package && held.iter().any(bears);
        members.iter().find(other).map(|(name, _)| name)
    };
    if let Some((own, other)) = found.as_ref().and_then(|own| Some((own, elsewhere(own)?))) {
        return Err(unborne(format!(
            "the packages {package} and {other} each hold a tested target whose executable bears the name {own}, and a run names an executable with no package, so a name that passed in one package's target would credit a row of the other's; a target that the manifest states with test = false runs no executable and is not counted"
        )));
    }
    found.ok_or_else(|| {
        let held = shown(targets);
        unborne(format!(
            "the package holds no such target at the judged commit; it holds {held}"
        ))
    })
}

/// `shown` is each of `targets`, a package's tested targets, as its name and its kinds, as a
/// refusal names what the package holds.
fn shown(targets: &[(String, Vec<String>)]) -> String {
    let held = targets.iter();
    let held = held.map(|(name, kinds)| format!("{name} ({})", kinds.join(", ")));
    held.collect::<Vec<_>>().join(", ")
}

/// `unrerunnable` says why the reproducer cannot rerun a test of the target `target` of
/// `package`, by `listing`, Cargo's metadata of the judged commit's packages, and `None` for a
/// target it takes: [`LIBRARY`] where the package holds a library of that kind, and the name
/// of an integration test of the package. The reproducer reads every other name as an
/// integration test's, so the test target of a binary, an example or a bench is none it can
/// rerun.
pub(super) fn unrerunnable(listing: &Value, package: &str, target: &str) -> Option<String> {
    let Some(targets) = targets(listing, package) else {
        return Some(format!(
            "cargo metadata lists no package {package} of the judged commit"
        ));
    };
    let taken = "the mutant run reruns a test of a package's library, as the target lib, or of one of its integration tests";
    if target == LIBRARY {
        let library = |kind: &String| kind == LIBRARY;
        let held = targets.iter().any(|(_, kinds)| kinds.iter().any(library));
        return (!held).then(|| {
            format!(
                "the package {package} holds no library of the kind lib, by which the reproducer finds a library's tests: {taken}"
            )
        });
    }
    let same = targets.iter().filter(|(name, _)| name == target);
    let found: Vec<&Vec<String>> = same.map(|(_, kinds)| kinds).collect();
    if found
        .iter()
        .any(|kinds| kinds.iter().any(|kind| kind == "test"))
    {
        return None;
    }
    Some(match found.first() {
        Some(kinds) => format!(
            "the target {target} of the package {package} is a {} target: {taken}",
            kinds.join(", ")
        ),
        None => format!("the package {package} holds no integration test {target}: {taken}"),
    })
}

/// `worded` is the word by which the reproducer takes the target of each of `tests`, the tests
/// of a record under the names of the test executables that the declared inventory lists
/// them by: for each, the one target of its package that Cargo tests, by `listing`, Cargo's
/// metadata of the judged commit's packages, and whose test executable bears that name, as
/// [`LIBRARY`] for a library and by its own name, as the manifest writes it, for every other
/// target. The inventory's name tells no library from an integration test of that name and
/// holds a `_` for each `-` of a target's name, so the word is read of the judged commit.
///
/// # Errors
///
/// Cargo's metadata lists no such package; no tested target of the package bears the
/// executable's name, or more than one does; the one that does is no library and is named
/// [`LIBRARY`], the word by which the reproducer takes a library; or it is one the reproducer
/// does not rerun, by [`unrerunnable`].
fn worded(listing: &Value, tests: &[Rerun<'_>]) -> Result<Vec<String>, Fault> {
    let mut words = Vec::new();
    for rerun in tests {
        let (package, own, test) = (rerun.package, rerun.target, rerun.test);
        let untaken = |why: String| {
            refusal(format!(
                "the reproducer takes no one target of {package} for the test {test}, which {INVENTORY} lists under {own}: {why}"
            ))
        };
        let Some(targets) = targets(listing, package) else {
            let why = format!("cargo metadata lists no package {package} of the judged commit");
            return Err(untaken(why));
        };
        let bears = |(name, _): &&(String, Vec<String>)| name.replace('-', "_") == own;
        let found: Vec<_> = targets.iter().filter(bears).collect();
        let [(name, kinds)] = found[..] else {
            return Err(untaken(format!(
                "{} tested targets of the package bear that executable's name at the judged commit, not one; it holds {}",
                found.len(),
                shown(&targets)
            )));
        };
        let library = kinds.iter().any(|kind| LIBRARIES.contains(&kind.as_str()));
        let word = match (library, name.as_str()) {
            (true, _) => LIBRARY,
            (false, LIBRARY) => {
                let why = "the target of that name is no library, and the reproducer takes the word lib as the package's library";
                return Err(untaken(why.to_owned()));
            }
            (false, name) => name,
        };
        if let Some(reason) = unrerunnable(listing, package, word) {
            return Err(refusal(reason));
        }
        words.push(word.to_owned());
    }
    Ok(words)
}

pub(super) struct Build {
    pub reproducer_words: &'static [&'static str],
    pub lane_variables: fn(&mut Environ),
}

const WORKSPACE_BUILD: Build = Build {
    reproducer_words: &[SELECTION],
    lane_variables: |_| {},
};

/// The name of the run of a test with the row's old text in place, for the files that it leaves
/// beside the copy's worktree.
const UNCHANGED: &str = "unchanged";

/// The variable by which libtest prints what a test writes where it passes as well. It stands in
/// the run that [`unprinted`] reads alone, and the reproducer hands it to the test executable.
const NOCAPTURE: &str = "RUST_TEST_NOCAPTURE";

/// How the rerun of one test ended.
enum Step {
    Passed,
    /// The test failed, and its stored output holds the row's expected text in no line.
    Unrelated,
    /// The run ends at this test.
    Ended(Verdict),
}

/// `halt` is the code under which the reproducer's exit `status` ends a rerun as incomplete:
/// its interruption and its watchdog, and `None` for every other exit.
fn halt(status: i32) -> Option<&'static str> {
    match status {
        INTERRUPTED => Some("interrupted"),
        WATCHDOG => Some("watchdog"),
        _ => None,
    }
}

/// `reproduced` runs `selected` once through the reproducer in the copy's worktree, as the child
/// `name`, with its artifacts beside the worktree in a directory that it makes and that takes no
/// entry standing at that name. It returns how the child ended, what it said on its standard
/// output and the directory. [`step`] words the build that `build` asks for.
///
/// # Errors
///
/// An entry stands at the name of the artifacts' directory, and the refusals of [`child`].
fn reproduced(
    copy: &Scratch<'_>,
    (environ, build): (&Environ, &[&str]),
    name: &str,
    selected: Rerun<'_>,
) -> Result<(Ended, String, PathBuf), Fault> {
    let (tree, artifacts) = (copy.tree(), copy.fresh(name)?);
    let words = [
        "reproduce-test",
        "--package",
        selected.package,
        "--target",
        selected.target,
        "--test",
        selected.test,
        "--attempts",
        "1",
        "--lane",
        "row",
        "--run-id",
        RUN_ID,
    ];
    let mut argv = vec![OsStr::new(SELF_IMAGE), tree.as_os_str()];
    argv.extend(
        words
            .into_iter()
            .chain(build.iter().copied())
            .map(OsStr::new),
    );
    argv.extend([OsStr::new("--artifacts"), artifacts.as_os_str()]);
    let ended = child(copy, name, &argv, environ)?;
    let beside = tree.parent().unwrap_or(&tree);
    let said = read_once(beside, format!("{name}.stdout"), STREAM_LIMIT)?;
    let said = String::from_utf8_lossy(&said).trim().to_owned();
    Ok((ended, said, artifacts))
}

fn stopped(run: &Run<'_>, test: &str, code: &str, why: &str) -> Verdict {
    let reason = format!("the rerun of {test} stopped: {why}");
    Verdict::ended(run.judge, Outcome::Incomplete, code, &reason)
}

/// `step` reruns `selected`, the test at `at` of the selection, through the reproducer in the
/// copy's worktree, its artifacts beside it in a directory that `step` makes and that takes no
/// entry standing at its name: a mismatch where the test fails with the row's
/// expected text in its stored output, and an incomplete run at an interruption or the
/// reproducer's watchdog. The reproducer is asked for the build that `build` words. Under
/// [`SELECTION`], the workspace arm's, it builds the target over the workspace's packages, as
/// the lane's steps build their targets, and takes the test executable of the selected test's
/// own package and target among those the build names, by the package's identity in Cargo's
/// metadata of the copy; without it, it builds the test's package alone. The reruns of one run
/// share the copy's build directory, so a later rerun of a target
/// finds it built. The reproducer's exit for a failed attempt is taken as the selected
/// test's failure only behind [`failed`], and the stored output is searched only behind that.
/// A mismatch's detail is `<test id> FAILED: <mutant.expect>`, the row's expected text as the
/// ledger states it and no word of the test's output, so that two runs of the row at one
/// commit hold it alike, whatever the failed test prints beside that text; it is written only
/// behind [`failed`] and a line that [`stored`] found, so no detail names a text that no line
/// of the selected test holds. That line is what the run says beside the detail, in the
/// report and on standard error and in no key.
///
/// # Errors
///
/// The reproducer ends with no verdict on the test: a refused request, a build that names no
/// one test executable of the package's target, a build failure or a
/// crash; its failed attempt is not the selected test's own failure, by [`failed`]; or an
/// entry stands at the name of the artifacts' directory.
fn step(
    run: &Run<'_>,
    copy: &Scratch<'_>,
    build: (&Environ, &[&str]),
    at: usize,
    selected: Rerun<'_>,
) -> Result<Step, Fault> {
    let test = selected.test;
    let (ended, said, artifacts) = reproduced(copy, build, &format!("reproduce-{at}"), selected)?;
    let stopped = |code: &str, why: &str| Step::Ended(stopped(run, test, code, why));
    Ok(match ended {
        Ended::Exit(NOT_REPRODUCED) => Step::Passed,
        Ended::Exit(REPRODUCED) => {
            let attempt = Attempt::read(&artifacts)?;
            failed(&attempt, test)?;
            match stored(&attempt, &copy.tree(), test, run.mutant.expect)? {
                None => Step::Unrelated,
                Some(line) => Step::Ended(Verdict {
                    outcome: Outcome::Mismatch,
                    detail: format!("{test} FAILED: {}", run.mutant.expect),
                    said: line,
                }),
            }
        }
        Ended::Exit(status) => match halt(status) {
            Some(code) => stopped(code, &said),
            None => {
                return Err(refusal(format!(
                    "the reproducer gave no verdict on {test}: exit {status}: {said}"
                )));
            }
        },
        Ended::Signal(signal) => stopped("interrupted", &format!("signal {signal}")),
    })
}

/// `unprinted` runs `selected`, whose failure under the mutant holds the row's expected text, once
/// more with the row's old text in place, which `rerun` has written back, and with the output of a
/// passing test on its streams. Only a text that the test does not print where it passes shows
/// that the row's own check rejected the mutant: a line that the test prints on its way stands in
/// the output of a failure at another check too. Each line of both streams is searched, the
/// harness's own among them, since a row's text is no part of a selected test's id. It returns
/// the verdict of a run that a signal or the watchdog stopped, and `None` where the mismatch
/// stands.
///
/// # Errors
///
/// The test fails with the old text in place as well; the test prints the row's expected text
/// where it passes; the reproducer gives no verdict; and the refusals of [`reproduced`], of
/// [`run_directory`] and of [`stream`]. Each is no verdict on the row.
fn unprinted(
    run: &Run<'_>,
    copy: &Scratch<'_>,
    (environ, build): (&Environ, &[&str]),
    selected: Rerun<'_>,
) -> Result<Option<Verdict>, Fault> {
    let (test, expect) = (selected.test, run.mutant.expect);
    let mut environ = environ.clone();
    environ::set(&mut environ, NOCAPTURE, "1".into());
    let (ended, said, artifacts) = reproduced(copy, (&environ, build), UNCHANGED, selected)?;
    let status = match ended {
        Ended::Exit(status) => status,
        Ended::Signal(signal) => {
            let why = format!("signal {signal}");
            return Ok(Some(stopped(run, test, "interrupted", &why)));
        }
    };
    match status {
        NOT_REPRODUCED => {}
        REPRODUCED => {
            return Err(refusal(format!(
                "{test} fails with the row's old text in place as well, so its failure is no rejection of the mutant: {said}"
            )));
        }
        status => match halt(status) {
            Some(code) => return Ok(Some(stopped(run, test, code, &said))),
            None => {
                return Err(refusal(format!(
                    "the reproducer gave no verdict on {test} with the row's old text in place: exit {status}: {said}"
                )));
            }
        },
    }
    let attempt = run_directory(&artifacts)?;
    for name in STREAMS {
        if stream(&artifacts, &attempt, name)?.contains(expect) {
            return Err(refusal(format!(
                "{test} prints the row's expected text on its {name} where it passes with the row's old text in place, so that text in its failure does not show that the row's own check rejected the mutant"
            )));
        }
    }
    Ok(None)
}

/// `excluded` is the words of the array `name` of `script`, the text of the lane's script at
/// the judged commit: the members that the lane leaves out of one of its builds of library
/// test targets, each behind `--exclude`. The array opens a line of the script, behind the
/// line's spaces, and ends at the next `)`.
///
/// # Errors
///
/// The script holds no such array, or its words are not pairs of `--exclude` and a member's
/// name: the build of a selection that the lane does not state would leave the kernel
/// library's test compiler and the tools library's in one build.
fn excluded<'a>(script: &'a str, name: &str) -> Result<Vec<&'a str>, Fault> {
    let opening = format!("{name}=(");
    let stated = script.match_indices(&opening).find_map(|(at, _)| {
        let line = script[..at].rsplit('\n').next().unwrap_or_default();
        let (words, _) = script[at + opening.len()..].split_once(')')?;
        line.trim().is_empty().then_some(words)
    });
    let words: Vec<&str> = stated.into_iter().flat_map(str::split_whitespace).collect();
    let member = |word: &str| {
        !word.starts_with('-')
            && word
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
    };
    let paired = |pair: &[&str]| matches!(pair, ["--exclude", name] if member(name));
    if stated.is_none() || !words.chunks(2).all(paired) {
        return Err(refusal(format!(
            "{LANE_SCRIPT} of the judged commit states no array {name} of --exclude and a member's name, the lane's selection of library tests"
        )));
    }
    Ok(words)
}

/// `selections` builds the workspace's library test targets in the copy as the lane's script
/// builds them: by the lane's two selections, [`LIBRARY_SELECTIONS`], in the lane's order,
/// each as the words [`LIBRARY_BUILD`] and the selection's exclusions, which [`excluded`]
/// reads of the judged commit's script, and names each child by `round` and the selection. The first holds the kernel library's test target and
/// leaves the tools library's out; the second finds the first's targets built. The
/// reproducer's own build of a library's test, one Cargo call over every member, then
/// compiles what both selections leave out and never the kernel library's test compiler and
/// the tools library's together, which pass a build runner's memory. The reproducer's call is the
/// build that a rerun's verdict rests on, and it is as it was. It returns the verdict of a
/// build that a signal stopped.
///
/// # Errors
///
/// The judged commit holds no lane script of UTF-8 text; the refusal of [`excluded`]; the
/// entry at the home's or the build directory's name is no directory of the caller's alone; a build does not start or
/// ends other than at exit 0, as under a mutant that does not build.
fn selections(
    run: &Run<'_>,
    copy: &Scratch<'_>,
    environ: &Environ,
    round: &str,
) -> Result<Option<Verdict>, Fault> {
    let unstated = || {
        refusal(format!(
            "{LANE_SCRIPT} is no UTF-8 file of the judged commit"
        ))
    };
    let script = run.side.file(LANE_SCRIPT)?.ok_or_else(unstated)?;
    let script = String::from_utf8(script).map_err(|_| unstated())?;
    for name in LIBRARY_SELECTIONS {
        let words = excluded(&script, name)?;
        let argv: Vec<&OsStr> = LIBRARY_BUILD.iter().chain(&words).map(OsStr::new).collect();
        given(copy)?;
        match child(copy, &format!("{round}-{name}"), &argv, environ)? {
            Ended::Exit(0) => {}
            Ended::Exit(status) => {
                return Err(refusal(format!(
                    "the build of the lane's selection {name} of library tests gave no test executables: exit {status}"
                )));
            }
            Ended::Signal(signal) => {
                let reason =
                    format!("signal {signal} stopped the build of the lane's selection {name}");
                let incomplete = Outcome::Incomplete;
                return Ok(Some(Verdict::ended(
                    run.judge,
                    incomplete,
                    "interrupted",
                    &reason,
                )));
            }
        }
    }
    Ok(None)
}

/// `rerun` applies the row's mutant in the copy and reruns each of `tests` in order through
/// the reproducer, with a build directory and a home directory beside the copy's worktree,
/// under the lane's
/// compiler and profile and the build that `build` words, by [`step`], and without the caller's
/// step files, start-up files, lock file's path, profile variables, run names and evidence. The
/// mutant's text is a new file that takes the target's name and mode, by
/// [`hit_gate::write_at_mode`], and no write to the file that stands there: a child of the copy
/// can have made the target a second name of a file outside the copy, one of the checkout's
/// among them, and that file keeps its bytes. `rerun` ends as a mismatch at
/// the first failed test whose stored output holds the row's expected text, with the detail
/// and the line that [`step`] gives it, and behind [`unprinted`]: the old text is written back,
/// the copy is held to the judged commit, each file of it, ahead of that run and behind it, and
/// a library's test is built by [`selections`] again. It ends as credited where
/// every test passes, a surviving mutant, and as incomplete at an interruption or the
/// reproducer's watchdog. The copy is held to the judged commit, but for the mutant's one
/// line, ahead of the first rerun and behind each rerun, ahead of every use of what that
/// rerun said. A rerun's child that changes tracked bytes or `HEAD` and restores them inside
/// its own run is not detected. The reruns of one copy share the home directory that
/// [`children`] made and the build directory, and each is held ahead of each rerun to a directory of the
/// caller's alone, by [`given`], as [`child`] holds the copy's temporary directory. Each rerun holds [`REQUIRE_BODY`], so a case
/// whose body does not run on the host fails, with no text of the row's, and leaves no
/// verdict. Ahead of the first rerun of a selection that holds a library's test, under a
/// `build` whose words for the reproducer name the workspace's selection, the
/// workspace's library test targets are built by the lane's two selections, by
/// [`selections`], and the copy is held to the judged commit and the mutant's line behind
/// them.
///
/// # Errors
///
/// The mutant's old text does not stand exactly once in its target; the mutant's text cannot be
/// written, where the refusal names the target and the step that failed; the copy differs from the
/// judged commit in another file than the target, or its `HEAD` names another commit, ahead
/// of the first rerun or behind one; the children's environment is refused, by [`children`]; the
/// refusals of [`selections`]; the
/// entry at the home's or the build directory's name is no directory of the caller's alone ahead of a rerun; the reproducer
/// gives no verdict on a test; a failed attempt is not the selected test's own failure; the
/// refusals of [`unprinted`] and a copy that differs from the judged commit ahead of its run or
/// behind it; or a test fails without the row's expected text and none fails
/// with it. Each leaves no receipt.
pub(super) fn rerun(
    run: &Run<'_>,
    copy: &Scratch<'_>,
    tests: &[Rerun<'_>],
    build: &Build,
) -> Result<Verdict, Fault> {
    let path = run.mutant.path;
    let file = copy.tree().join(path);
    let unread = |error: std::io::Error| Fault::system(&file, &error);
    let before = fs::read_to_string(&file).map_err(unread)?;
    let mode = fs::metadata(&file).map_err(unread)?.permissions();
    let changed = run.mutant.applied(&before)?;
    let write = |text: &str, mode: fs::Permissions| {
        hit_gate::write_at_mode(&file, text, mode).map_err(|refused| {
            let target = format!("the mutant's target {path} in the scratch copy");
            failed_write(&refused, &file, &target)
        })
    };
    write(&changed, mode.clone())?;
    let alone = || {
        copy.held()?;
        match copy.differs(Some((path, changed.as_bytes())))? {
            None => Ok(()),
            Some(other) => Err(refusal(format!(
                "the scratch copy differs from the judged commit at {other}, beside {path}"
            ))),
        }
    };
    alone()?;
    let mut environ = children(run.environ, &workflow(run)?, copy)?;
    environ::set(&mut environ, REQUIRE_BODY, "1".into());
    (build.lane_variables)(&mut environ);
    // The lane's two builds stand ahead of a reproducer's call that builds over the
    // workspace's packages, the workspace lane's: under the words of another lane's build,
    // which name no such selection, the reproducer builds the test's own package alone.
    let workspace = build.reproducer_words.contains(&SELECTION);
    if workspace && tests.iter().any(|rerun| rerun.target == LIBRARY) {
        let stopped = selections(run, copy, &environ, "build")?;
        alone()?;
        if let Some(verdict) = stopped {
            return Ok(verdict);
        }
    }
    let (mut ended, mut unrelated) = (None, None);
    for (at, selected) in tests.iter().enumerate() {
        given(copy)?;
        // The copy is held to the judged commit and the mutant's one line behind each rerun
        // that returned, ahead of any use of what the rerun said: a child that changed the
        // copy for one test, where a later one puts it back, leaves no verdict.
        let stepped = step(run, copy, (&environ, build.reproducer_words), at, *selected)?;
        alone()?;
        match stepped {
            Step::Passed => {}
            Step::Unrelated => {
                unrelated.get_or_insert(selected.test);
            }
            Step::Ended(verdict) => {
                ended = Some((verdict, *selected));
                break;
            }
        }
    }
    let ended = match ended {
        Some((verdict, selected)) if verdict.outcome == Outcome::Mismatch => {
            write(&before, mode)?;
            let unchanged = || {
                copy.held()?;
                match copy.differs(None)? {
                    None => Ok(()),
                    Some(other) => Err(refusal(format!(
                        "the scratch copy differs from the judged commit at {other}, with the row's old text in place"
                    ))),
                }
            };
            unchanged()?;
            if workspace && selected.target == LIBRARY {
                let stopped = selections(run, copy, &environ, UNCHANGED)?;
                unchanged()?;
                if let Some(verdict) = stopped {
                    return Ok(verdict);
                }
            }
            given(copy)?;
            let stopped = unprinted(run, copy, (&environ, build.reproducer_words), selected)?;
            unchanged()?;
            Some(stopped.unwrap_or(verdict))
        }
        ended => ended.map(|(verdict, _)| verdict),
    };
    match (ended, unrelated) {
        (Some(verdict), _) => Ok(verdict),
        (None, Some(test)) => Err(refusal(format!(
            "{test} failed without the row's expected text in its stored output, which is no rejection through the row's own check"
        ))),
        (None, None) => {
            let passed = tests.iter().map(|rerun| format!("{} ... ok", rerun.test));
            let passed: Vec<String> = passed.collect();
            let (commit, passed) = (run.commit, passed.join("; "));
            Ok(Verdict {
                outcome: Outcome::Credited,
                detail: format!("the mutant survived at {commit}; {passed}"),
                said: String::new(),
            })
        }
    }
}

/// `workflow` is the text of the hosted workflow as the judged commit of `run` holds it.
///
/// # Errors
///
/// The judged commit holds no workflow of UTF-8 text.
pub(super) fn workflow(run: &Run<'_>) -> Result<String, Fault> {
    let unstated = || refusal(format!("{WORKFLOW} is no UTF-8 file of the judged commit"));
    let workflow = run.side.file(WORKFLOW)?.ok_or_else(unstated)?;
    String::from_utf8(workflow).map_err(|_| unstated())
}

/// `pin` is the value that `stated` holds for the pin `name`: the scalars of the `env` block
/// of the hosted workflow at the judged commit, as the reader the tool `weaken-orderings`
/// takes its pins by reads that block.
///
/// # Errors
///
/// The workflow states no such pin or states it empty: a lane under a caller's value would
/// judge another toolchain or another install than the judged commit names. A pin in a form
/// that reader takes as no entry is the refusal of [`entries`], ahead of this one.
pub(super) fn pin<'a>(stated: &'a [(String, String)], name: &str) -> Result<&'a str, Fault> {
    match stated.iter().find(|(held, _)| held == name) {
        Some((_, value)) if !value.is_empty() => Ok(value),
        _ => Err(refusal(format!(
            "{} states no {name}, bare or in matched quotes, so the lane's recipe has no value for it",
            block()
        ))),
    }
}

/// The words by which a refusal names the `env` block of the hosted workflow at the judged
/// commit.
fn block() -> String {
    format!("the env block of {WORKFLOW} at the judged commit")
}

/// `entries` is the scalars of the `env` block of `workflow`, the text of the hosted workflow
/// at the judged commit, as the reader the tool `weaken-orderings` takes its pins by reads
/// that block.
///
/// # Errors
///
/// That reader refuses the workflow: a line of its `env` block is neither blank, a comment
/// nor an entry of a name and one value; a value stands bare where YAML reads a number, a
/// boolean, a null, a block, an alias, an anchor or a tag; or a line behind `jobs:` names a
/// pin or `RUSTUP_TOOLCHAIN` again, in another form than the one that restates `STABLE`. The
/// hosted workflow gives its jobs the value that YAML reads and a job its own override, so a
/// lane under the text written could judge another toolchain
/// or install than the hosted lane runs.
pub(super) fn entries(workflow: &str) -> Result<Vec<(String, String)>, Fault> {
    scalars(workflow).map_err(|reason| refusal(format!("{} {reason}", block())))
}

/// `pinned` sets each of [`TOOLCHAINS`] and of [`NATIVE`] in `environ` to the value that `workflow` states for it, the
/// text of the hosted workflow at the judged commit, over what the caller's environment holds
/// under the name, each by [`pin`].
///
/// # Errors
///
/// The refusal of [`entries`], and the refusal of [`pin`] for the first pin that the workflow
/// does not state.
pub(super) fn pinned(environ: &mut Environ, workflow: &str) -> Result<(), Fault> {
    let stated = entries(workflow)?;
    for name in TOOLCHAINS.into_iter().chain(NATIVE) {
        environ::set(environ, name, pin(&stated, name)?.into());
    }
    Ok(())
}

/// `built` sets in `environ` the compiler and the profile of the lane's builds, over what the
/// caller's environment holds under their names: `RUSTUP_TOOLCHAIN` as the `STABLE` that
/// `workflow` states, the text of the hosted workflow at the judged commit, the toolchain
/// under which the lane's script starts Cargo, and each value of [`PROFILE`]. The toolchain
/// binds a Cargo that rustup starts, as the lane's is.
///
/// # Errors
///
/// The refusal of [`entries`], and the refusal of [`pin`] for `STABLE`.
fn built(environ: &mut Environ, workflow: &str) -> Result<(), Fault> {
    let stable = pin(&entries(workflow)?, "STABLE")?.to_owned();
    environ::set(environ, "RUSTUP_TOOLCHAIN", stable.into());
    for (name, value) in PROFILE {
        environ::set(environ, name, value.into());
    }
    Ok(())
}

/// `housed` gives `environ` the home directory `home` in the place of the caller's, behind
/// naming the caller's homes of the toolchain manager and of Cargo in it. Each of [`HOMES`]
/// that `caller` does not name, or names empty, is set to its directory below the caller's
/// own `HOME`, where the toolchain manager and Cargo look for it under that caller, so a
/// child under the new home reads the caller's installs. A home that the caller names stays
/// as `environ` holds it, which is an absolute path behind [`inherited`]. For a caller whose
/// `HOME` is unset or empty, a home that the caller does not name is the relative path
/// `.rustup` or `.cargo`, which a child reads inside the scratch copy's worktree, where no
/// install stands.
pub(super) fn housed(environ: &mut Environ, caller: &Environ, home: &Path) {
    let stood = environ::get(caller, "HOME").cloned().unwrap_or_default();
    for (name, below) in HOMES {
        if environ::get(caller, name).is_none_or(|named| named.is_empty()) {
            environ::set(environ, name, Path::new(&stood).join(below).into());
        }
    }
    environ::set(environ, "HOME", home.into());
}

pub(super) fn stepped(
    copy: &Scratch<'_>,
    environ: &Environ,
    steps: &[&str],
    module: Option<&str>,
    home: bool,
) -> Result<Option<String>, Fault> {
    let mut stopped = None;
    for (at, step) in steps.iter().enumerate() {
        if home {
            // A step of the lane can leave a link or another entry at the home's name, below
            // which the next step would write outside the copy. Under `home`, each step takes
            // the home only where it reads, with no link followed, as a directory of the
            // caller's alone.
            copy.made("home")?;
        }
        let mut argv = vec!["/bin/sh", "-c", step];
        argv.extend(module.iter().flat_map(|module| ["lane", *module]));
        let argv: Vec<&OsStr> = argv.into_iter().map(OsStr::new).collect();
        let name = format!("lane-{at}");
        // The supervisor gives the negated number of a signal that ended a step's leader,
        // and a shell 128 and the number for a command that a signal ended. A step so
        // ended is an interruption where this process recorded no signal as well; every
        // other status stays with the evidence.
        stopped = match child(copy, &name, &argv, environ)? {
            Ended::Signal(signal) => Some(format!("signal {signal} stopped the lane's run")),
            Ended::Exit(status) if !(0..=128).contains(&status) => Some(format!(
                "a signal ended the lane's step {name}: status {status}"
            )),
            Ended::Exit(_) => None,
        };
        if stopped.is_some() {
            break;
        }
    }
    copy.unchanged()?;
    Ok(stopped)
}

pub(super) fn first_ended(beside: &Path) -> String {
    let read = match read_once(beside, "lane-0.stderr", STREAM_LIMIT) {
        Ok(read) => read,
        Err(unread) => {
            let why = unread.reason();
            return format!("the error stream of the lane's first step could not be read: {why}");
        }
    };
    let text = String::from_utf8_lossy(&read);
    match text.lines().rev().find(|line| !line.trim().is_empty()) {
        Some(line) => format!(
            "the lane's first step ended its error stream with: {}",
            pointer::shown(line.trim_end())
        ),
        None => "the lane's first step wrote nothing to its error stream".to_owned(),
    }
}

impl Arm for Workspace {
    fn jobs(&self) -> &'static [&'static str] {
        &[WORKSPACE]
    }

    fn exact(&self) -> bool {
        true
    }

    fn entry(&self, _checkout: &Checkout<'_>, name: &str) -> Result<String, Fault> {
        Ok(format!("{name} ... ok"))
    }

    /// A lane whose suite's own judge turns the run down stops at that judgment, ahead of its
    /// `contract` step and of its lab step behind that one, and writes neither [`CONTRACT`]
    /// nor [`LAB_LOG`]. `credit` refuses each absent file twice under no record: as an
    /// evidence file whose digest the receipt does not bind, ahead of the suite's own refusal,
    /// and behind that refusal, ahead of the records' refusals, as the contract case's missing
    /// line and as the lab log that cannot be read. The arm names those four refusals, by
    /// `credit`'s own words for them ([`UNBOUND_DIGEST`] ahead of each file's name,
    /// [`NO_CONTRACT_LINE`], and [`UNREAD_RUN`] behind the lab log's name), where `receipt`
    /// shows that stop: it reads completed, its saved report is not credited, as `credit`
    /// reads that report where it refuses the selection by it, and it binds no digest of
    /// either file. Every other refusal stands: of a committed name, of a file that differs
    /// from its digest and of another evidence file, these four under a receipt whose saved
    /// report is credited, since a lane that passed its suite goes on to both steps, and
    /// these four under a receipt that binds a digest of one of the two files, which shows
    /// another state than a stop ahead of both steps.
    fn passed_over(&self, refused: &Refused, receipt: &Value) -> bool {
        let reason = match (&refused.record, &refused.reason) {
            (Value::Null, Value::String(reason)) => reason.to_str().unwrap_or_default(),
            _ => return false,
        };
        let absent = match refused.code {
            "unbound-input" => {
                let name = reason.strip_prefix(UNBOUND_DIGEST);
                name == Some(CONTRACT) || name == Some(LAB_LOG)
            }
            "missing-result" => {
                let unread = reason.strip_prefix(LAB_LOG);
                reason.ends_with(NO_CONTRACT_LINE)
                    || unread.is_some_and(|run| run.starts_with(UNREAD_RUN))
            }
            _ => false,
        };
        let Value::Object(held) = receipt else {
            return false;
        };
        let completed = text(held, "completion") == Some(Completion::Completed.word());
        let selection = dict_of(held.get("selection").unwrap_or(&Value::Null));
        let saved = dict_of(selection.get("report").unwrap_or(&Value::Null));
        let credited = saved.get("credited").is_some_and(python::truthy);
        let bound = matches!(
            held.get("inputs"),
            Some(Value::Object(inputs))
                if inputs.get(CONTRACT).is_some() || inputs.get(LAB_LOG).is_some()
        );
        absent && completed && !credited && !bound
    }

    /// The lane's steps run in the copy's worktree with `EVIDENCE` naming `evidence`, the
    /// workflow's count of Cargo's jobs and of test threads, Cargo's terminal settings in their
    /// plain form, [`TERM`] and [`CONCISE`], whatever the caller holds under those names,
    /// none of the caller's step files or start-up files, no lock file's path of the caller's, under no Cargo configuration in effect at the worktree's top that names one, which [`unlocked`] refuses ahead of the first step, and a home directory
    /// beside the worktree, made by the recipe itself for the caller alone whatever the caller's umask, with no entry taken that stands at its name, under which the lane script keeps its build directory. The
    /// workflow's pins of the toolchains and of the native install are of two kinds. The
    /// versions and the commits, [`TOOLCHAINS`] and [`NATIVE`], are values: the recipe reads them from the judged
    /// commit's workflow and sets them over the caller's, by [`pinned`]. The places stay the
    /// caller's, since they name a host's own directories: `SPDK_PKG_CONFIG_PATH`, and the
    /// toolchain and Cargo homes, as [`inherited`] takes a home that the caller names and, for
    /// a caller whose `HOME` is set, as `.rustup` and `.cargo` below that `HOME` for a home the
    /// caller does not name. With `HOME` unset or empty, a home that the caller does not name
    /// is the relative path `.rustup` or `.cargo`, which a child of the lane reads inside the
    /// scratch copy's worktree: no toolchain stands there at the lane's start, and a rustup
    /// that installs a missing toolchain installs the lane's pinned ones there.
    /// A step's status decides one thing: a step that a signal ended,
    /// by its status, is an interruption, whether or not this process recorded the signal.
    /// Every other status decides nothing: the
    /// evidence states the run's end, and the receipt step saves the lane's receipt from it,
    /// read from the copy, whose `HEAD` and whose tracked files are held to the judged commit
    /// behind the lane's steps, behind a step that a signal stopped as behind the last: an
    /// interrupted run over a copy that departs from the commit is refused, and gives no
    /// incomplete verdict.
    ///
    /// Limit: the copy is compared at its making and behind the lane's two steps, not between
    /// them and not inside them. A change of a tracked file or of `HEAD` that stands at that
    /// end is refused. A child of the lane (its script, a test of the suite, a process they
    /// start) that changes tracked bytes or `HEAD` and restores them ahead of that
    /// comparison, itself or through a later child, is not detected: the first step is one
    /// child that runs the whole suite and the lane's later scripts, which the suite may
    /// write. A later child of the lane can so have built or run on bytes other than the
    /// commit's, the evidence that the receipt step reads can rest on such bytes, and the
    /// receipt is written all the same.
    ///
    /// # Errors
    ///
    /// The judged commit holds no workflow of UTF-8 text or its workflow states a pin in no
    /// form [`pinned`] takes, ahead of the lane's first step; the refusal of [`inherited`]; the refusals of [`unlocked`], ahead of the lane's first step; the copy's directories cannot be
    /// made; an entry at the home's name that is no directory of the caller's alone, ahead of a step; a child of the lane was not seen to stop; the copy departs from the judged commit
    /// behind the lane's steps; and the refusals of the receipt step.
    fn recipe(
        &self,
        run: &Run<'_>,
        copy: &Scratch<'_>,
        evidence: &Path,
    ) -> Result<Option<String>, Fault> {
        let home = copy.fresh("home")?;
        let mut environ = inherited(run.environ)?;
        let stood = environ::get(run.environ, "HOME")
            .cloned()
            .unwrap_or_default();
        for (name, below) in HOMES {
            if environ::get(run.environ, name).is_none_or(|home| home.is_empty()) {
                environ::set(&mut environ, name, Path::new(&stood).join(below).into());
            }
        }
        environ::set(&mut environ, "HOME", home.into());
        environ::set(&mut environ, "EVIDENCE", evidence.into());
        environ::set(&mut environ, JOBS.0, JOBS.1.into());
        environ::set(&mut environ, THREADS.0, THREADS.1.into());
        for (name, value) in TERM.into_iter().chain([CONCISE]) {
            environ::set(&mut environ, name, value.into());
        }
        pinned(&mut environ, &workflow(run)?)?;
        unlocked(&environ, copy)?;
        let stopped = stepped(copy, &environ, &RECIPE, None, true)?;
        if stopped.is_some() {
            return Ok(stopped);
        }
        copy.stands()?;
        let tree = copy.tree();
        let checkout = Checkout::read(&tree)?;
        let (job, revision) = (Text::from(run.judge.job), Text::from(run.commit));
        let (saved, read_only) = (None, false);
        let lane = ("receipt", &job, None, evidence, saved, read_only);
        judged(&checkout, lane, Vec::new(), &revision, &environ)?;
        Ok(None)
    }

    /// For a selection of exact tests the arm asks Cargo once, in a scratch copy of the judged
    /// commit, for the package's targets, and returns the name under which a lane's run
    /// reports the judge's target, by [`borne`]; a record's targets are the inventory's, and
    /// its plan names none. Under `mutant` the plan also refuses what a mutant run cannot rest
    /// on: a record's test that no one required target of the declared inventory lists, since
    /// the reproducer takes a test by its package and target; a selection with
    /// no test and an expected text that is part of a selected test's id; of exact tests,
    /// a target the reproducer does not take, by [`unrerunnable`]; and a record's test whose
    /// inventory target is no one target of the judged commit that the reproducer takes, by
    /// [`worded`], for which the arm asks Cargo as for exact tests.
    fn planned(
        &self,
        run: &Run<'_>,
        mutant: bool,
    ) -> Result<Result<Option<String>, String>, Fault> {
        let tests = match mutant {
            true => selected(run)?,
            false => Vec::new(),
        };
        let exact = match &run.judge.selection {
            Selection::Exact {
                package, target, ..
            } => Some((package, target)),
            Selection::Record(_) if mutant => None,
            Selection::Record(_) => return Ok(Ok(None)),
        };
        let listing = match surveyed(run)? {
            Ok(listing) => listing,
            Err(interrupted) => return Ok(Err(interrupted)),
        };
        let Some((package, target)) = exact else {
            return worded(&listing, &tests).map(|_| Ok(None));
        };
        let own = borne(&listing, package, target)?;
        match unrerunnable(&listing, package, target).filter(|_| mutant) {
            Some(reason) => Err(refusal(reason)),
            None => Ok(Ok(Some(own))),
        }
    }

    /// The tests of a record are rerun in the targets that [`worded`] reads of the judged
    /// commit, from Cargo's metadata in the mutant's own copy, ahead of the mutant's line: the
    /// arm's plan read the same commit and hands the run its reported name alone. A signal
    /// during that reading ends the arm ahead of the mutant's line, as the inner `Err`: the
    /// mutant was not applied, and the run writes no receipt of one. The reading and the
    /// reruns are two
    /// children of one copy, and [`children`] makes the home directory of each anew and takes
    /// no entry that stands at its name: the reading's home is moved aside here behind the
    /// reading, to the name `home-of-the-reading` beside the worktree, with what the reading
    /// left there, so the first rerun starts under a home that holds nothing, and the
    /// reading's home goes with the copy. One copy holds one reading, so the name is taken
    /// once. That reading starts a
    /// child in the copy, so the copy is held to the judged commit behind it, its `HEAD` and
    /// each file: the mutant's line is applied to the commit's own bytes, and the comparison
    /// of [`rerun`], which takes the changed target as the text it wrote, passes no other
    /// change of the target.
    ///
    /// # Errors
    ///
    /// The refusals of the reading, of [`worded`] and of [`rerun`]; the reading's home cannot
    /// be moved aside; and the copy's `HEAD` or a file of it differs from the judged commit behind
    /// the reading.
    fn mutant(&self, run: &Run<'_>) -> Result<Result<Verdict, String>, Fault> {
        let tests = selected(run)?;
        Scratch::within(run.top, run.environ, run.commit, |copy| {
            let Selection::Record(_) = run.judge.selection else {
                return rerun(run, copy, &tests, &WORKSPACE_BUILD).map(Ok);
            };
            let words = match listing(run, copy)? {
                Ok(listing) => worded(&listing, &tests)?,
                Err(interrupted) => return Ok(Err(interrupted)),
            };
            let home = copy.beside("home");
            let aside = copy.beside("home-of-the-reading");
            fs::rename(&home, &aside).map_err(|error| Fault::system(&home, &error))?;
            copy.held()?;
            if let Some(other) = copy.differs(None)? {
                return Err(refusal(format!(
                    "the scratch copy differs from the judged commit at {other} behind the reading of the record's targets, ahead of the mutant's line"
                )));
            }
            let tests = tests.iter().zip(&words);
            let tests = tests.map(|(rerun, target)| Rerun { target, ..*rerun });
            rerun(run, copy, &tests.collect::<Vec<_>>(), &WORKSPACE_BUILD).map(Ok)
        })
    }
}
