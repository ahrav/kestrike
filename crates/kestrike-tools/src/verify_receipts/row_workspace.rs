//! The `workspace` arm of the command `row`: the entry of a test in a credited detail line, the
//! lane's own recipe and receipt step for a clean-tree run, and the mutant run, which reruns
//! the selection's tests in a scratch copy through the tool `reproduce-test`.
//!
//! Invariants: every child the arm starts runs in the scratch copy and writes beside it, with
//! the scratch directory's own build directory. A mutant run ends as a mismatch only at a
//! selected test that the reproducer reports as failed and whose stored output holds the row's
//! expected text outside the lines the test harness prints around a failure.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use super::admit::{Checkout, INVENTORY};
use super::command::judged;
use super::fault::Fault;
use super::pointer::WORKSPACE;
use super::pointer_ledgers::beside;
use super::pointer_links::{record, texts};
use super::pointer_sides::Tree;
use super::row::{Arm, Run, Verdict, closing};
use super::row_copy::{Scratch, mutated};
use super::row_receipt::{Outcome, refusal};
use super::shared::{read_json, spelled};
use crate::chaos_contract::{under, yaml_list};
use crate::environ::{self, Environ};
use crate::json::{Text, Value};
use crate::process::{self, INTERRUPT};
use crate::red_green::expected::unframed;
use crate::red_green::runner::{INTERRUPTED, NOT_REPRODUCED, REPRODUCED, WATCHDOG};
use crate::test_run::{Stop, Supervised, supervise};

/// The link that names the image this process runs, which starts the reproducer.
const SELF_IMAGE: &str = "/proc/self/exe";
/// The lane's steps ahead of its receipt step, as the hosted workflow's `workspace` job runs
/// them: the lane under its limit of 303 minutes, then its summary.
const RECIPE: [&str; 2] = [
    "exec timeout --kill-after=60s 303m bash scripts/rust-lane.sh workspace",
    "exec bash scripts/rust-lane.sh summary workspace",
];

/// The arm of the job `workspace`.
pub(super) struct Workspace;

/// `child` runs `argv` in the worktree of `copy` as the leader of a session of its own with
/// exactly `environ`, its streams in the files `<name>.stdout` and `<name>.stderr` beside the
/// worktree, and stops its group at a signal recorded for this process. It returns the child's
/// exit status, or as the inner error the signal that interrupted it.
///
/// # Errors
///
/// The signal handlers cannot be installed, the child cannot start, or its group cannot be
/// stopped.
fn child(
    copy: &Scratch<'_>,
    name: &str,
    argv: &[&OsStr],
    environ: &Environ,
) -> Result<Result<i32, i32>, Fault> {
    process::install_handlers().map_err(|error| Fault::system(Path::new("sigaction"), &error))?;
    let argv: Vec<OsString> = argv.iter().map(OsString::from).collect();
    let files = ["stdout", "stderr"].map(|stream| copy.beside(&format!("{name}.{stream}")));
    let unstarted = |why: &dyn std::fmt::Display| refusal(format!("{name} did not run: {why}"));
    let tree = copy.tree();
    match supervise(
        &INTERRUPT,
        &argv,
        &files[0],
        &files[1],
        Some(&tree),
        environ,
    ) {
        Ok(Supervised::Exited(status)) => Ok(Ok(status)),
        Ok(Supervised::Unstarted(error)) => Err(unstarted(&error)),
        Err(Stop::Refused { code, .. }) if code == INTERRUPTED => {
            Ok(Err(INTERRUPT.recorded().unwrap_or_default()))
        }
        Err(stop) => Err(unstarted(&stop)),
    }
}

/// `tests` is each test of the run's selection with the package and the target the reproducer
/// takes it by: the judge's own for a selection of exact tests, and for a record each of its
/// tests under the one required target of the test inventory that lists it, the package's
/// library as `lib`.
fn tests<'a>(run: &Run<'a>, inventory: &'a Value) -> Result<Vec<[&'a str; 3]>, Fault> {
    let judge = run.judge;
    let Some(id) = judge.record else {
        let named = [
            judge.package.unwrap_or_default(),
            judge.target.unwrap_or_default(),
        ];
        return Ok(judge
            .tests
            .iter()
            .map(|test| [named[0], named[1], *test])
            .collect());
    };
    let members = |value: Option<&'a Value>| match value {
        Some(Value::Object(members)) => members.iter().collect(),
        _ => Vec::new(),
    };
    let member = |value: &'a Value, name: &str| match value {
        Value::Object(members) => members.get(name),
        _ => None,
    };
    let held = record(&run.checkout.catalog, id)?;
    let listed = held.and_then(|held| texts(member(held, "tests")));
    let mut resolved = Vec::new();
    for test in listed.unwrap_or_default() {
        let mut found = Vec::new();
        for (package, entry) in members(member(inventory, "ordinary")) {
            for (target, listing) in members(member(entry, "required")) {
                let lists = texts(member(listing, "tests")).is_some_and(|ids| ids.contains(&test));
                if let (true, Some(package), Some(target)) =
                    (lists, package.to_str(), target.to_str())
                {
                    let library = target == package.replace('-', "_");
                    found.push([package, if library { "lib" } else { target }, test]);
                }
            }
        }
        let [one] = found[..] else {
            let count = found.len();
            return Err(refusal(format!(
                "{count} required targets of {INVENTORY} list the test {test}, not one"
            )));
        };
        resolved.push(one);
    }
    Ok(resolved)
}

/// `frozen` refuses a mutant target that no item of `frozen_paths` of the run's project file
/// covers: the file the judge names, or the `project.yaml` beside the ledger. An item that
/// names the one file covers it.
fn frozen(run: &Run<'_>) -> Result<(), Fault> {
    let beside = beside(run.judge.ledger, "project.yaml");
    let project = run.judge.project.unwrap_or(&beside);
    let source = Tree::new(run.top, run.environ).side.file(project)?;
    let source = source.and_then(|bytes| String::from_utf8(bytes).ok());
    let items = yaml_list(
        &Text::from(source.unwrap_or_default()),
        "frozen_paths",
        None,
    );
    let target = run.mutant.path;
    if under(&Text::from(target), &items) {
        return Ok(());
    }
    Err(refusal(format!(
        "no item of frozen_paths of the project file {project} covers the mutant's target {target}"
    )))
}

/// `stored` is the line of a failed test's stored output, in the one run directory under
/// `artifacts`, that holds `expect` outside the lines the harness prints around a failure, with
/// the worktree's own path cut from it; `None` where no such line holds the text.
fn stored(
    artifacts: &Path,
    tree: &Path,
    test: &str,
    expect: &str,
) -> Result<Option<String>, Fault> {
    let unread = |path: &Path, error: std::io::Error| Fault::system(path, &error);
    let mut runs = fs::read_dir(artifacts).map_err(|error| unread(artifacts, error))?;
    let (Some(Ok(run)), None) = (runs.next(), runs.next()) else {
        let artifacts = artifacts.display();
        return Err(refusal(format!(
            "{artifacts} holds no single run of the reproducer"
        )));
    };
    for stream in ["attempt-1.stdout", "attempt-1.stderr"] {
        let file = run.path().join(stream);
        let output = fs::read(&file).map_err(|error| unread(&file, error))?;
        let kept = unframed(&output, &Text::from(test));
        let holds = |line: &&[u8]| {
            line.windows(expect.len())
                .any(|part| part == expect.as_bytes())
        };
        if let Some(line) = kept.as_bytes().split(|byte| *byte == b'\n').find(holds) {
            let line = String::from_utf8_lossy(line).replace(&format!("{}/", tree.display()), "");
            return Ok(Some(line.trim().to_owned()));
        }
    }
    Ok(None)
}

/// `rerun` applies the row's mutant in the copy and reruns each of `tests` in order through
/// the reproducer, in the copy's worktree with a build directory beside it. It ends as a
/// mismatch at the first failed test whose stored output holds the row's expected text, as
/// credited where every test passes, a surviving mutant, and as incomplete at an interruption
/// or the reproducer's watchdog.
///
/// # Errors
///
/// The mutant's old text does not stand exactly once in its target; the copy differs from the
/// judged commit in another file than the target, before or after the rerun; the reproducer
/// ends in another way; or a test fails without the row's expected text and none fails with
/// it. Each leaves no receipt.
fn rerun(run: &Run<'_>, copy: &Scratch<'_>, tests: &[[&str; 3]]) -> Result<Verdict, Fault> {
    let mutant = &run.mutant;
    let (tree, path) = (copy.tree(), mutant.path);
    let file = tree.join(path);
    let unread = |error: std::io::Error| Fault::system(&file, &error);
    let before = fs::read_to_string(&file).map_err(unread)?;
    let changed = mutated(&before, mutant.old, mutant.new).map_err(|count| {
        refusal(format!(
            "the mutant's old text stands {count} times in {path}, not once"
        ))
    })?;
    fs::write(&file, &changed).map_err(unread)?;
    let alone = || match copy.differs(Some((path, changed.as_bytes())))? {
        None if changed != before => Ok(()),
        None => Err(refusal(format!("the mutant changes nothing of {path}"))),
        Some(other) => Err(refusal(format!(
            "the scratch copy differs from the judged commit at {other}, beside {path}"
        ))),
    };
    alone()?;
    let mut environ = run.environ.clone();
    environ::set(
        &mut environ,
        "CARGO_TARGET_DIR",
        copy.beside("target").into(),
    );
    let (mut verdict, mut failed) = (None, None);
    for (at, [package, target, test]) in tests.iter().enumerate() {
        let name = format!("reproduce-{at}");
        let artifacts = copy.beside(&name);
        let words = [
            "reproduce-test",
            "--package",
            package,
            "--target",
            target,
            "--test",
            test,
        ];
        let words = words
            .iter()
            .chain(&["--attempts", "1", "--lane", "row", "--artifacts"]);
        let mut argv = vec![OsStr::new(SELF_IMAGE), tree.as_os_str()];
        argv.extend(words.map(OsStr::new));
        argv.push(artifacts.as_os_str());
        let ended = child(copy, &name, &argv, &environ)?;
        let said = fs::read_to_string(copy.beside(&format!("{name}.stdout")));
        let said = said.unwrap_or_default().trim().to_owned();
        let stopped = |why: String| Verdict {
            outcome: Outcome::Incomplete,
            detail: format!("{test}: {why}"),
        };
        verdict = Some(match ended {
            Ok(NOT_REPRODUCED) => continue,
            Ok(REPRODUCED) => match stored(&artifacts, &tree, test, mutant.expect)? {
                Some(line) => Verdict {
                    outcome: Outcome::Mismatch,
                    detail: format!("{test} FAILED: {line}"),
                },
                None => {
                    failed.get_or_insert(*test);
                    continue;
                }
            },
            Ok(INTERRUPTED | WATCHDOG) => stopped(said),
            Ok(status) => {
                return Err(refusal(format!(
                    "the reproducer gave no verdict on {test}: exit {status}: {said}"
                )));
            }
            Err(signal) => stopped(format!("interrupted by signal {signal}")),
        });
        break;
    }
    alone()?;
    match (verdict, failed) {
        (Some(verdict), _) => Ok(verdict),
        (None, Some(test)) => Err(refusal(format!(
            "{test} failed without the row's expected text in its stored output, which is no rejection through the row's own check"
        ))),
        (None, None) => {
            let passed: Vec<String> = tests
                .iter()
                .map(|[.., test]| format!("{test} ... ok"))
                .collect();
            let detail = format!(
                "the mutant survived at {}; {}",
                run.commit,
                passed.join("; ")
            );
            Ok(Verdict {
                outcome: Outcome::Credited,
                detail,
            })
        }
    }
}

impl Arm for Workspace {
    fn jobs(&self) -> &'static [&'static str] {
        &[WORKSPACE]
    }

    fn entry(&self, _checkout: &Checkout<'_>, name: &str) -> Result<String, Fault> {
        Ok(format!("{name} ... ok"))
    }

    /// The lane's steps run in the copy's worktree with `EVIDENCE` naming `evidence`, no step
    /// summary of the caller's and a home directory beside the worktree, under which the lane
    /// script keeps its build directory; the toolchain and Cargo homes stay the caller's. A
    /// step's status decides nothing: the evidence states the run's end, and the receipt step
    /// saves the lane's receipt from it, read from the copy.
    fn recipe(
        &self,
        run: &Run<'_>,
        copy: &Scratch<'_>,
        evidence: &Path,
    ) -> Result<Option<Verdict>, Fault> {
        let home = copy.beside("home");
        fs::create_dir(&home).map_err(|error| Fault::system(&home, &error))?;
        let mut environ = run.environ.clone();
        let stood = environ::get(run.environ, "HOME")
            .cloned()
            .unwrap_or_default();
        for (name, below) in [("RUSTUP_HOME", ".rustup"), ("CARGO_HOME", ".cargo")] {
            if environ::get(run.environ, name).is_none_or(|home| home.is_empty()) {
                environ::set(&mut environ, name, Path::new(&stood).join(below).into());
            }
        }
        environ::set(&mut environ, "HOME", home.into());
        environ::set(&mut environ, "EVIDENCE", evidence.into());
        environ::remove(&mut environ, "GITHUB_STEP_SUMMARY");
        for (at, step) in RECIPE.iter().enumerate() {
            let argv = ["/bin/sh", "-c", step].map(OsStr::new);
            if let Err(signal) = child(copy, &format!("lane-{at}"), &argv, &environ)? {
                let detail = format!("the lane's run was interrupted by signal {signal}");
                return Ok(Some(Verdict {
                    outcome: Outcome::Incomplete,
                    detail,
                }));
            }
        }
        let tree = copy.tree();
        let checkout = Checkout::read(&tree)?;
        let job = Text::from(run.judge.job);
        let lane = ("receipt", &job, None, evidence, None, false);
        judged(
            &checkout,
            lane,
            Vec::new(),
            &Text::from(run.commit),
            &environ,
        )?;
        Ok(None)
    }

    fn mutant(&self, run: &Run<'_>) -> Result<Verdict, Fault> {
        frozen(run)?;
        let inventory = read_json(&spelled(&run.top.join(INVENTORY)))?;
        let tests = tests(run, &inventory)?;
        let copy = Scratch::new(run.top, run.environ, run.commit)?;
        closing(rerun(run, &copy, &tests), copy.close())
    }
}
