//! The workspace arm's unit cases: the reading of the reproducer's exit, a child of the arm in
//! a scratch copy, what a child inherits of the caller's environment, the outcomes and the
//! streams of a failed attempt, the arm's recipe against the hosted workflow: the steps the
//! arm runs in a scratch copy are the steps of the workflow's `workspace` job, under the job's
//! count of Cargo's jobs and the workflow's own pins; and the judgment of a row over a run of
//! the lane that its suite's own judge turned down, ahead of the lane's `contract` step.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::super::admit::{Checkout, WORKFLOW};
use super::super::command::{Judged, UNREAD_RUN, judged};
use super::super::credit::{NO_CONTRACT_LINE, Refused, UNBOUND_DIGEST};
use super::super::evidence::named;
use super::super::pointer::WORKSPACE;
use super::super::pointer_links::{Judge, Selection, text, texts};
use super::super::pointer_sides::Tree;
use super::super::records::records_of;
use super::super::row::{Mutant, Run, report, verdict};
use super::super::row_copy::Scratch;
use super::super::row_copy_tests::Temporary;
use super::super::unheld::{LAB_CASES, LANE_SCRIPT, MOUNT_CASE, listed_cases};
use super::super::values::said;
use super::{
    Attempt, CONTRACT, Ended, HOMES, Held, JOBS, LAB_LOG, LIBRARY_BUILD, LIBRARY_SELECTIONS,
    LINE_BOUNDS, PROFILE, RECIPE, REQUIRE_BODY, Rerun, STREAM_LIMIT, THREADS, Workspace, borne,
    built, child, children, excluded, failed, first_ended, halt, held, inherited, pinned, settled,
    stored, unrerunnable, worded,
};
use crate::environ::{self, Environ};
use crate::json::{Object, Value};
use crate::measurement_frame::tracked_tree::{self, commit, repository};
use crate::ownership::foreign_toolchain_paths;
use crate::paths::tests::Scratch as Directory;
use crate::plants::LOCKFILE_PATH;
use crate::process::Leader;
use crate::red_green::evidence::STREAMS;
use crate::red_green::runner::{INTERRUPTED, NOT_REPRODUCED, REJECTED, REPRODUCED, WATCHDOG};
use crate::temp_dir::make_temp_dir;
use crate::test_run::{Stop, Supervised};
use crate::text::Text;

/// The lane's pins that are values, as the `env` block of the hosted workflow states them: the
/// two toolchains, and the native install's two versions and two commits.
const PINS: [&str; 6] = [
    "STABLE",
    "NIGHTLY",
    "SPDK_VERSION",
    "DPDK_VERSION",
    "SPDK_COMMIT",
    "DPDK_COMMIT",
];

/// The reproducer's interruption and its watchdog end a rerun as incomplete, each under its
/// own code; a passed and a failed test are its verdicts, and every other exit is none.
#[test]
fn the_reproducer_s_interruption_and_watchdog_alone_halt_a_rerun() {
    assert_eq!(halt(INTERRUPTED), Some("interrupted"));
    assert_eq!(halt(WATCHDOG), Some("watchdog"));
    let others = (-1..=255).filter(|status| ![INTERRUPTED, WATCHDOG].contains(status));
    for status in others.chain([NOT_REPRODUCED, REPRODUCED]) {
        assert_eq!(halt(status), None, "exit {status}");
    }
}

/// A scratch copy of a commit that the repository lacks is refused ahead of its directory, and
/// a child that cannot start in a copy is a refusal that names the child; the copy's removal
/// then leaves the temporary directory empty and the repository with its one worktree. The
/// temporary directory stands beside the test executable, in the build's own directory, since
/// a copy is made only under a directory the caller alone controls, which the system's shared
/// one is not; where the build's directory is one another user can write, the copy is refused
/// there as well, and the case holds that refusal.
#[test]
fn a_child_that_cannot_start_is_refused_by_name_and_the_copy_is_removed() {
    let repository = repository("row-child", &[("a.txt", b"a\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let beside = std::env::current_exe().expect("the test executable's path");
    let beside = beside.parent().expect("the executable's directory");
    let scratch = make_temp_dir("row-child-tmp-", beside).expect("a directory beside it");
    let scratch = Temporary(scratch);
    let mut environ = tracked_tree::environ();
    environ::set(&mut environ, "TMPDIR", scratch.0.clone().into());
    let shared = foreign_toolchain_paths(&scratch.0).expect("the directory's owners read");
    if !shared.is_empty() {
        let refused = Scratch::within(top, &environ, &head, |_| Ok(()));
        let reason = refused.expect_err("no copy").reason().to_string();
        assert!(
            reason.starts_with("no scratch copy: another user owns or can write "),
            "{reason}"
        );
        return;
    }
    let held = || {
        fs::read_dir(&scratch.0)
            .expect("the directory lists")
            .count()
    };
    let absent = "0123456789abcdef0123456789abcdef01234567";
    let refused = Scratch::within(top, &environ, absent, |_| Ok(()));
    let reason = refused.expect_err("no copy").reason().to_string();
    assert!(
        reason.starts_with("no scratch copy: git lists no tree of "),
        "{reason}"
    );
    assert_eq!(held(), 0, "a refused copy leaves no directory");
    let ended = Scratch::within(top, &environ, &head, |copy| {
        assert_eq!(held(), 1, "the copy stands while its work runs");
        let program = copy.beside("no-such-program");
        child(copy, "step", &[program.as_os_str()], &environ).map(drop)
    });
    let reason = ended.expect_err("a child that cannot start");
    let reason = reason.reason().to_string();
    assert!(reason.starts_with("step did not run: "), "{reason}");
    assert_eq!(held(), 0, "a closed copy leaves no directory");
    let listed = tracked_tree::git(top, &["worktree", "list", "--porcelain"]).stdout;
    let listed = String::from_utf8_lossy(&listed)
        .matches("worktree ")
        .count();
    assert_eq!(listed, 1, "a closed copy leaves no worktree");
}

/// The `workspace` job of the hosted workflow runs the lane under its limit and Cargo's job
/// count, then the lane's summary, then the receipt step, in that order, and the arm's recipe
/// holds the first two word for word. The workflow gives each job its count of test threads,
/// and the arm's recipe holds that count.
#[test]
fn the_recipe_is_the_workspace_job_s_steps_ahead_of_its_receipt_step() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = fs::read_to_string(top.join(WORKFLOW)).expect("the hosted workflow reads");
    let (shared, _) = workflow
        .split_once("\njobs:\n")
        .expect("the workflow holds its jobs");
    let threads = format!("\n  {}: \"{}\"\n", THREADS.0, THREADS.1);
    assert!(
        shared.contains(&threads),
        "the workflow's environment holds {threads:?}"
    );
    let (_, job) = workflow
        .split_once("\n  workspace:\n")
        .expect("the workflow holds the workspace job");
    let job = job.split("\n  campaigns:\n").next().unwrap_or_default();
    let words: Vec<&str> = job.split_whitespace().collect();
    let words = words.join(" ");
    let jobs = format!("env: {}: \"{}\" run: >- {}", JOBS.0, JOBS.1, RECIPE[0]);
    let summary = RECIPE[1].strip_prefix("exec ").expect("the summary step");
    let receipt =
        "run: bash scripts/tool.sh verify-receipts credit --job workspace --evidence evidence";
    let mut rest = words.as_str();
    for step in [jobs.as_str(), &format!("run: {summary}"), receipt] {
        let (_, behind) = rest
            .split_once(step)
            .unwrap_or_else(|| panic!("the workspace job holds, in order: {step}"));
        rest = behind;
    }
}

/// The lane's pins that are values are the judged commit's: the recipe sets each of them to
/// what the workflow states, over a caller's value of the name, and leaves the caller's places
/// as they stand. The checkout's own workflow states each pin in a form the reader takes, with
/// the two versions quoted and the two commits bare. A workflow that lacks a pin or states it
/// empty is refused by the pin's name; one that states it with an unmatched quote or as two
/// words is refused by the pin's name and the line, and one that states it behind its jobs
/// by the name and that line, so no lane runs under a caller's value in its place.
#[test]
fn the_lane_s_version_pins_are_the_judged_workflow_s_and_its_places_the_caller_s() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = fs::read_to_string(top.join(WORKFLOW)).expect("the hosted workflow reads");
    let places = ["SPDK_PKG_CONFIG_PATH", "RUSTUP_HOME", "CARGO_HOME"];
    let mut environ = environ::Environ::new();
    for name in PINS.iter().chain(&places) {
        environ::set(&mut environ, name, format!("/caller/{name}").into());
    }
    pinned(&mut environ, &workflow).expect("the checkout's workflow states each pin");
    let held = |name: &str| {
        let value = environ::get(&environ, name).expect("the name stays set");
        value.to_str().expect("a value of UTF-8").to_owned()
    };
    for name in PINS {
        let stated = [
            format!("\n  {name}: \"{}\"\n", held(name)),
            format!("\n  {name}: {}\n", held(name)),
        ];
        assert!(
            !held(name).starts_with("/caller/")
                && stated.iter().any(|line| workflow.contains(line)),
            "{name} is the workflow's: {}",
            held(name)
        );
    }
    for name in places {
        assert_eq!(
            held(name),
            format!("/caller/{name}"),
            "a place stays the caller's"
        );
    }
    let whole = "env:\n  STABLE: \"1.99.0\"\n  NIGHTLY: nightly-2026-07-27\n  SPDK_VERSION: '25.5.1'\n  DPDK_VERSION: \"25.03.0\"\n  SPDK_COMMIT: 44b2\n  DPDK_COMMIT: cf36 # bare\n\njobs:\n  workspace:\n";
    let mut environ = vec![("STABLE".into(), "0.0.0".into())];
    pinned(&mut environ, whole).expect("each pin is stated");
    let values = PINS.map(|name| environ::get(&environ, name).cloned().unwrap_or_default());
    assert_eq!(
        values,
        [
            "1.99.0",
            "nightly-2026-07-27",
            "25.5.1",
            "25.03.0",
            "44b2",
            "cf36"
        ]
    );
    let without = |line: &str, put: &str| whole.replacen(line, put, 1);
    let version = "  SPDK_VERSION: '25.5.1'\n";
    let unstated = |name: &str| format!("states no {name}, bare or in matched quotes, ");
    let shown = |name: &str, line: &str| {
        format!("states no {name} in a form the reader takes: its line {line:?} is neither ")
    };
    for (text, name, said) in [
        (
            without("  DPDK_COMMIT: cf36 # bare\n", ""),
            "DPDK_COMMIT",
            unstated("DPDK_COMMIT"),
        ),
        (without("\"1.99.0\"", "\"\""), "STABLE", unstated("STABLE")),
        (
            without("nightly-2026", "'nightly-2026"),
            "NIGHTLY",
            shown("NIGHTLY", "  NIGHTLY: 'nightly-2026-07-27"),
        ),
        (
            without(version, "") + version,
            "SPDK_VERSION",
            "is overridden behind jobs: by the line \"  SPDK_VERSION: '25.5.1'\", which names SPDK_VERSION: ".to_owned(),
        ),
        (
            without("44b2", "44b2 of a fork"),
            "SPDK_COMMIT",
            shown("SPDK_COMMIT", "  SPDK_COMMIT: 44b2 of a fork"),
        ),
    ] {
        assert_ne!(text, whole, "{name}");
        let mut environ = vec![(name.into(), "a caller's value".into())];
        let refused = pinned(&mut environ, &text).expect_err("a pin with no value");
        let reason = refused.reason().to_string();
        assert!(reason.contains(&said), "{text:?}: {reason}");
    }
}

/// A rerun builds a mutated copy as the lane builds the judged commit. What its children hold
/// names the toolchain that the workflow states as `STABLE`, under which the lane's script
/// starts its Cargo, and the lane's three values of the dev profile, each over a caller's
/// value of the name; the lane's script exports those three for the `workspace` job in the
/// words the case reads. A workflow that states no `STABLE` is refused by the pin's name, so
/// no rerun builds under a caller's toolchain in its place.
#[test]
fn a_rerun_builds_under_the_judged_workflow_s_stable_and_the_lane_s_profile() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |path: &str| fs::read_to_string(top.join(path)).expect("a file of the checkout");
    let (workflow, lane) = (read(WORKFLOW), read(LANE_SCRIPT));
    let names = ["RUSTUP_TOOLCHAIN"].into_iter();
    let names = names.chain(PROFILE.map(|(name, _)| name));
    let caller = |name: &str| (name.into(), "a caller's value".into());
    let mut environ: environ::Environ = names.map(caller).collect();
    built(&mut environ, &workflow).expect("the checkout's workflow states STABLE");
    let held = |name: &str| {
        let value = environ::get(&environ, name).expect("the name stays set");
        value.to_str().expect("a value of UTF-8").to_owned()
    };
    let stable = format!("\n  STABLE: \"{}\"\n", held("RUSTUP_TOOLCHAIN"));
    assert!(workflow.contains(&stable), "the toolchain is {stable:?}");
    assert!(lane.contains("STABLE_CARGO=(cargo \"+$STABLE\")\n"));
    assert_eq!(
        PROFILE.map(|(name, _)| held(name)),
        PROFILE.map(|pair| pair.1)
    );
    let [level, debug, units] = PROFILE;
    let exported = format!(
        "\n  export {}={} {}={}\n  export {}=${}\n",
        level.0, level.1, debug.0, debug.1, units.0, debug.0
    );
    assert!(lane.contains(&exported), "the lane exports {exported:?}");
    assert_eq!(units.1, debug.1, "the build override takes the debug level");
    let mut environ = vec![caller("RUSTUP_TOOLCHAIN")];
    let unpinned = "env:\n  NIGHTLY: nightly-2026-07-27\n\njobs:\n  workspace:\n";
    let refused = built(&mut environ, unpinned).expect_err("a workflow with no STABLE");
    let reason = refused.reason().to_string();
    assert!(reason.contains("states no STABLE, "), "{reason}");
}

/// The variable that each rerun holds bears the name that the kernel crate's mount fixture
/// reads. The fixture fails a case that did not run its body under the variable that its own
/// `REQUIRE_BODY` names, in `crates/kestrike/src/bind/fixture.rs`; a rerun that set another
/// name would pass such a case and report a surviving mutant that no check met. The case
/// reads the fixture's name from the one line of that source that declares the constant, and
/// holds the arm's [`REQUIRE_BODY`] to it: it fails where the two names differ, and where the
/// source declares the constant in no such line or in more than one.
#[test]
fn a_rerun_holds_the_variable_that_the_mount_fixture_reads() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = top.join("crates/kestrike/src/bind/fixture.rs");
    let fixture = fs::read_to_string(fixture).expect("the mount fixture's source reads");
    let declared: Vec<&str> = fixture
        .lines()
        .filter_map(|line| line.split_once("const REQUIRE_BODY: &str = \""))
        .filter_map(|(_, rest)| rest.strip_suffix("\";"))
        .collect();
    assert_eq!(declared, [REQUIRE_BODY], "the names the fixture declares");
}

/// No variable of the caller's sets a value of a Cargo profile in a child of the arm. What a
/// child inherits holds no name that opens with `CARGO_PROFILE_`: of the dev profile, of the
/// test profile, whose values Cargo takes over the dev profile's for a test build, or of
/// another. The lane's steps start from that, and a rerun's build setup then sets the lane's
/// three values, so those three are the family that a rerun's children hold. A caller's
/// `CARGO_PROFILE_TEST_DEBUG_ASSERTIONS=false`, under which a mutated copy would be built
/// without the assertions the lane builds with, so reaches no build of the arm. A name that
/// only resembles the family, and Cargo's other variables, stay the caller's.
#[test]
fn no_child_holds_a_profile_variable_of_the_caller_s() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = fs::read_to_string(top.join(WORKFLOW)).expect("the hosted workflow reads");
    let conflicting = [
        ("CARGO_PROFILE_DEV_OPT_LEVEL", "3"),
        ("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false"),
        ("CARGO_PROFILE_TEST_OPT_LEVEL", "3"),
        ("CARGO_PROFILE_TEST_DEBUG_ASSERTIONS", "false"),
        ("CARGO_PROFILE_TEST_OVERFLOW_CHECKS", "false"),
        ("CARGO_PROFILE_RELEASE_LTO", "fat"),
    ];
    let others = [
        ("CARGO_PROFILES", "no name of the family"),
        ("CARGO_TERM_COLOR", "never"),
        ("PATH", "/usr/bin"),
    ];
    let named = conflicting.iter().chain(&others);
    let caller: environ::Environ = named
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
    let family = |environ: &environ::Environ| {
        let held = environ.iter().filter_map(|(name, value)| {
            let name = name
                .to_str()
                .filter(|name| name.starts_with("CARGO_PROFILE_"))?;
            Some((name.to_owned(), value.to_str()?.to_owned()))
        });
        held.collect::<Vec<_>>()
    };
    let mut held = inherited(&caller).expect("no home is relative");
    let handed = family(&held);
    assert!(handed.is_empty(), "the lane's steps start with {handed:?}");
    for (name, value) in others {
        assert_eq!(environ::get(&held, name), Some(&value.into()), "{name}");
    }
    built(&mut held, &workflow).expect("the checkout's workflow states STABLE");
    let lane = PROFILE.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(family(&held), lane, "what a rerun's children hold");
}

/// A pin that the workflow states bare, in a form that YAML reads as a number, is refused by
/// the pin's name in words that ask for quotes, and the recipe's environment takes no pin of
/// that workflow: the hosted workflow reads a bare `25.10` as a number, so a lane under the
/// text written could run under another version than the hosted lane's. The same value in
/// quotes is the pin's value.
#[test]
fn a_pin_stated_bare_as_a_number_is_refused_by_name_and_the_same_value_in_quotes_is_taken() {
    let workflow = |version: &str| {
        format!(
            "env:\n  STABLE: \"1.99.0\"\n  NIGHTLY: nightly-2026-07-27\n  SPDK_VERSION: {version}\n  DPDK_VERSION: \"25.03.0\"\n  SPDK_COMMIT: 44b2\n  DPDK_COMMIT: cf36\n\njobs:\n  workspace:\n"
        )
    };
    let mut environ = vec![("SPDK_VERSION".into(), "a caller's value".into())];
    let refused = pinned(&mut environ, &workflow("25.10")).expect_err("a bare number");
    assert_eq!(
        refused.reason().to_string(),
        format!(
            "the env block of {WORKFLOW} at the judged commit states SPDK_VERSION as the bare value 25.10, which YAML reads as a number, a boolean or a null and not as the text written: write it in quotes"
        )
    );
    assert_eq!(environ::get(&environ, "STABLE"), None);
    pinned(&mut environ, &workflow("\"25.10\"")).expect("a quoted value is a text");
    let version = environ::get(&environ, "SPDK_VERSION");
    assert_eq!(version, Some(&"25.10".into()));
}

/// A workflow whose `env` mapping holds a line that is no entry is refused ahead of any child,
/// by the line: the mapping here is indented by one space and its block-valued `NOTE` holds a
/// `STABLE` at two spaces, which is the pin to a reader of lines and a part of the note to
/// the hosted workflow, whose `STABLE` is the quoted one. Neither the environment of the
/// lane's recipe nor that of the two children the command starts itself is built from such
/// a workflow, so no lane and no rerun runs under the planted toolchain: both refusals are of
/// the class of the refusal of a bare number, by which the command ends at exit 2, and no
/// name is set. So is a workflow whose job states a pin of the lane again behind `jobs:`,
/// each pin by its name.
#[test]
fn a_workflow_whose_env_mapping_holds_a_line_that_is_no_entry_is_refused_ahead_of_any_child() {
    let planted = "env:\n NOTE: |\n  STABLE: 1.80.0\n  NIGHTLY: nightly-1\n  SPDK_VERSION: a\n  DPDK_VERSION: b\n  SPDK_COMMIT: c\n  DPDK_COMMIT: d\n STABLE: \"1.90.0\"\n\njobs:\n  workspace:\n";
    let typed = "env:\n  STABLE: 1.90\n\njobs:\n";
    let class = built(&mut Vec::new(), typed).expect_err("a bare number");
    let class = class.class();
    let mut environ = environ::Environ::new();
    let taken = [
        pinned(&mut environ, planted).map(|()| "the recipe's pins"),
        built(&mut environ, planted).map(|()| "the children's toolchain"),
    ];
    let set: Vec<_> = environ.iter().map(|(name, value)| (name, value)).collect();
    assert!(taken.iter().all(Result::is_err), "{taken:?} with {set:?}");
    for refused in taken {
        let refused = refused.expect_err("a line that is no entry");
        let named = format!(
            "the env block of {WORKFLOW} at the judged commit holds the line \" NOTE: |\", which is neither blank, a comment nor"
        );
        let reason = refused.reason().to_string();
        assert!(reason.starts_with(&named), "{reason}");
        assert_eq!(refused.class(), class);
    }
    assert!(environ.is_empty(), "{environ:?}");
    for name in PINS {
        let again = format!(
            "env:\n  STABLE: \"1.99.0\"\n\njobs:\n  workspace:\n    env:\n      {name}: other\n"
        );
        let refused = built(&mut environ, &again).expect_err(name);
        let reason = refused.reason().to_string();
        let named = format!(", which names {name}: ");
        assert!(reason.contains(&named), "{name}: {reason}");
    }
}

/// No child of the arm inherits the name of a file that a step of the caller's workflow writes
/// or that a shell runs at its start: what a child inherits holds no step file and neither
/// `BASH_ENV` nor `ENV`, and every other variable of the caller in its order, a name that only
/// opens with one of those among them.
#[test]
fn no_child_inherits_a_step_file_or_a_shell_s_start_up_file() {
    let names = [
        "PATH",
        "GITHUB_STEP_SUMMARY",
        "BASH_ENV",
        "HOME",
        "ENV",
        "GITHUB_ENV",
        "GITHUB_OUTPUT",
        "GITHUB_PATH",
        "GITHUB_STATE",
        "ENVIRONMENT",
    ];
    let value = |name: &&str| (name.into(), "a caller's value".into());
    let environ: environ::Environ = names.iter().map(value).collect();
    let kept = inherited(&environ).expect("no home is relative");
    let kept = kept.into_iter().map(|(name, _)| name);
    let kept: Vec<_> = kept.collect();
    assert_eq!(kept, ["PATH", "HOME", "ENVIRONMENT"]);
}

/// No variable of the caller's gives a child of the arm a lock file outside its copy. What a
/// child inherits holds no `CARGO_RESOLVER_LOCKFILE_PATH`, the name the tool's plant runner
/// takes out of its builds' environment, and the lane's steps run under that; Cargo's other
/// variables stay the caller's. The two children that the command starts itself, the
/// reading of the package's targets and the reproducer, hold the name again, set to the lock
/// file of their copy's worktree, whether the caller's environment holds none or another
/// path: Cargo then resolves from the copy's lock file over any configuration file.
#[test]
fn no_child_inherits_the_path_of_a_lock_file_outside_its_copy() {
    assert_eq!(LOCKFILE_PATH, "CARGO_RESOLVER_LOCKFILE_PATH");
    let mut environ = tracked_tree::environ();
    environ::set(&mut environ, LOCKFILE_PATH, "/elsewhere/Cargo.lock".into());
    environ::set(&mut environ, "CARGO_HOME", "/caller/cargo".into());
    let inherited = inherited(&environ).expect("no home is relative");
    assert_eq!(environ::get(&inherited, LOCKFILE_PATH), None);
    let home = environ::get(&inherited, "CARGO_HOME");
    assert_eq!(home, Some(&"/caller/cargo".into()));
    let repository = repository("row-lock", &[("Cargo.lock", b"version = 4\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let Some(scratch) = Temporary::private("row-lock-tmp-") else {
        return;
    };
    let workflow = "env:\n  STABLE: \"1.99.0\"\n\njobs:\n  workspace:\n";
    for caller in [None, Some("/elsewhere/Cargo.lock")] {
        let mut environ = tracked_tree::environ();
        environ::set(&mut environ, "TMPDIR", scratch.0.clone().into());
        if let Some(path) = caller {
            environ::set(&mut environ, LOCKFILE_PATH, path.into());
        }
        let held = Scratch::within(top, &environ, &head, |copy| {
            let children = children(&environ, workflow, copy)?;
            let held = environ::get(&children, LOCKFILE_PATH).cloned();
            Ok((held, copy.tree().join("Cargo.lock")))
        });
        let (held, own) = held.expect("the copy is made and closed");
        assert!(own.ends_with("tree/Cargo.lock"), "{own:?}");
        assert_eq!(held, Some(own.into()), "the caller holds {caller:?}");
    }
}

/// The command's own two children, the reading of the package's targets and the reproducer,
/// run under a home directory of their copy's own. What they hold names as `HOME` the
/// directory `home` beside their copy's worktree, which the command made for the caller
/// alone, whatever home the caller holds: a test that writes below its home writes beside the
/// copy, and the directory goes with the copy. The caller's installs of the toolchain manager
/// and of Cargo stay the ones the children read. A home of either that the caller names stays
/// as named, a relative one joined behind the caller's directory; one that the caller does
/// not name, or names empty, is `.rustup` or `.cargo` below the caller's own home, where both
/// look for it under the caller's `HOME`, and that relative path for a caller with no home.
/// The path of the copy's lock file stays bound. The caller's home of the case is a path
/// that names no directory, so no home of a user is read or written.
#[test]
fn the_command_s_own_children_hold_a_home_of_their_copy_and_the_caller_s_installs() {
    let repository = repository("row-home", &[("Cargo.lock", b"version = 4\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let Some(scratch) = Temporary::private("row-home-tmp-") else {
        return;
    };
    let workflow = "env:\n  STABLE: \"1.99.0\"\n\njobs:\n  workspace:\n";
    let here = std::env::current_dir().expect("the working directory reads");
    let caller = "/caller/home";
    let joined = here.join("toolchains/rustup").into_os_string();
    for (home, named, read) in [
        (
            Some(caller),
            [None, None],
            ["/caller/home/.rustup".into(), "/caller/home/.cargo".into()],
        ),
        (
            Some(caller),
            [Some("/caller/rustup"), Some("")],
            ["/caller/rustup".into(), "/caller/home/.cargo".into()],
        ),
        (
            Some(caller),
            [Some("toolchains/rustup"), Some("/caller/cargo")],
            [joined, "/caller/cargo".into()],
        ),
        (None, [None, None], [".rustup".into(), ".cargo".into()]),
    ] {
        let mut environ = tracked_tree::environ();
        environ::set(&mut environ, "TMPDIR", scratch.0.clone().into());
        let names = ["HOME"].into_iter().chain(HOMES.map(|(name, _)| name));
        for (name, value) in names.zip([home].into_iter().chain(named)) {
            match value {
                Some(value) => environ::set(&mut environ, name, value.into()),
                None => environ::remove(&mut environ, name),
            }
        }
        let held = Scratch::within(top, &environ, &head, |copy| {
            let children = children(&environ, workflow, copy)?;
            let held = |name: &str| environ::get(&children, name).cloned();
            let own = copy.beside("home");
            let made = fs::symlink_metadata(&own).ok();
            let made = made.map(|made| (made.is_dir(), made.mode() & 0o777));
            let homes = HOMES.map(|(name, _)| held(name).unwrap_or_default());
            let lock = (held(LOCKFILE_PATH), copy.tree().join("Cargo.lock"));
            Ok((held("HOME"), own, made, homes, lock))
        });
        let (held, own, made, homes, lock) = held.expect("the copy is made and closed");
        let caller = (home, named);
        assert_eq!(
            held,
            Some(own.clone().into()),
            "the caller holds {caller:?}"
        );
        assert_eq!(made, Some((true, 0o700)), "the caller holds {caller:?}");
        assert!(!own.exists(), "the home goes with the copy");
        assert_eq!(homes, read, "the caller holds {caller:?}");
        assert_eq!(lock.0, Some(lock.1.into()), "the caller holds {caller:?}");
    }
}

/// A child of the arm starts in its copy's worktree, where a home of the toolchain or of Cargo
/// that the caller names by a relative path would name a place inside the copy and not the
/// caller's install. What a child inherits holds each such home joined behind the directory
/// this process runs in, the caller's own, as the tool's launcher resolves it for the tool's
/// build. An absolute home and an empty one stay as the caller has them, and a home the
/// caller does not name is not set.
#[test]
fn a_child_inherits_a_relative_home_as_a_path_from_the_caller_s_directory() {
    let here = std::env::current_dir().expect("the working directory reads");
    let homes = ["RUSTUP_HOME", "CARGO_HOME"];
    let held = |values: [Option<&str>; 2]| {
        let named = homes.iter().zip(values);
        let environ = named.filter_map(|(name, value)| Some((name.into(), value?.into())));
        let inherited = inherited(&environ.collect()).expect("the working directory reads");
        homes.map(|name| environ::get(&inherited, name).cloned())
    };
    assert_eq!(
        held([Some("toolchains/rustup"), Some("../cargo")]),
        ["toolchains/rustup", "../cargo"].map(|home| Some(here.join(home).into()))
    );
    assert_eq!(
        held([Some("/caller/rustup"), Some("")]),
        [Some("/caller/rustup".into()), Some("".into())]
    );
    assert_eq!(
        held([None, Some("cargo")]),
        [None, Some(here.join("cargo").into())]
    );
}

/// `searched` is the search for the row's text `expect` in a new reading of the one attempt
/// under `artifacts`: [`stored`] over what [`Attempt::read`] reads there.
fn searched(
    artifacts: &Path,
    tree: &Path,
    test: &str,
    expect: &str,
) -> Result<Option<String>, super::Fault> {
    Attempt::read(artifacts).and_then(|read| stored(&read, tree, test, expect))
}

/// `failure` is the output of the test harness for `test`, failed with `message`.
fn failure(test: &str, message: &str) -> String {
    format!(
        "\nrunning 1 test\ntest {test} ... FAILED\n\nfailures:\n\n---- {test} stdout ----\n\nthread '{test}' (1) panicked at src/lib.rs:6:5:\n{message}\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\n\nfailures:\n    {test}\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.00s\n\n"
    )
}

/// `harness` is the output of a target's own harness that ran two tests: `passed` passed, and
/// `failed` failed with `message` on a line of its captured output.
fn harness(passed: &str, failed: &str, message: &str) -> String {
    format!(
        "\nrunning 2 tests\ntest {passed} ... ok\ntest {failed} ... FAILED\n\nfailures:\n\n---- {failed} stdout ----\n\nthread '{failed}' (1) panicked at src/lib.rs:6:5:\n{message}\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\n\nfailures:\n    {failed}\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n\n"
    )
}

/// The rejection is the row's own check's: a failed attempt is the selected test's failure only where the attempt's outcome lines
/// report that test, and no other, as failed. The reproducer's exit states a failed attempt by
/// the failed count of the one summary line. A harness of the target's own that ran the
/// selected test, which passed, beside another that failed with the row's text leaves that
/// text in the attempt's output, under the other test's header; the attempt
/// is refused ahead of the search for a rejection's line, with the selected test and what the output reports, and the search alone refuses that line as one outside the selected test's block. So are
/// an attempt in which the selected test failed beside another, one whose output reports no
/// test as failed, one that reports the selected test as passed and as failed, one of more
/// lines than the arm reads as outcomes, and one that holds the mark of a killed run. An
/// attempt in which the selected test alone failed is the selected test's, beside a test
/// that passed or alone.
#[test]
fn a_failed_attempt_is_the_selected_test_s_only_where_that_test_alone_failed() {
    let scratch = Directory::new("row-failed");
    let [artifacts, tree] = ["artifacts", "tree"].map(|name| scratch.0.join(name));
    let run = artifacts.join("row-1-row");
    fs::create_dir_all(&run).expect("the run directory is made");
    let [stdout, stderr] = STREAMS.map(|stream| run.join(format!("attempt-1.{stream}")));
    fs::write(&stderr, "").expect("the standard error is written");
    let (test, other, expect) = ("unit::one", "unit::other", "moved by 2");
    let line = "the counter moved by 2, the statement has 1";
    let attempt = |output: &str| {
        fs::write(&stdout, output).expect("the standard output is written");
        let read = Attempt::read(&artifacts);
        let judged = read.and_then(|read| failed(&read, test));
        judged.map_err(|refused| refused.reason().to_string())
    };
    assert_eq!(attempt(&failure(test, line)), Ok(()));
    assert_eq!(attempt(&harness(other, test, line)), Ok(()));
    let refused = attempt(&harness(test, other, line)).expect_err("another test failed");
    assert_eq!(
        refused,
        "the rerun of unit::one ended as a failed attempt whose output reports unit::other as failed and unit::one as passed: the selected test is not the one test that failed, so the failure is not shown to be its own"
    );
    let alone = searched(&artifacts, &tree, test, expect).expect_err("no block of the test");
    let alone = alone.reason().to_string();
    assert!(
        alone.contains("outside that test's own block"),
        "the search alone finds the other test's line outside the selected test's block: {alone}"
    );
    let both = failure(test, line) + &failure(other, line);
    let unshown = "the selected test is not the one test that failed";
    for (output, reports) in [
        (
            both,
            "reports unit::one, unit::other as failed and no test as passed",
        ),
        (
            failure(test, line).replace("test unit::one ... FAILED\n", ""),
            "reports no test as failed and no test as passed",
        ),
        (
            harness(test, test, line),
            "reports unit::one as failed and unit::one as passed",
        ),
        (
            (0..5)
                .map(|at| failure(&format!("unit::t{at}"), line))
                .collect(),
            "reports unit::t0, unit::t1, unit::t2 and 2 more as failed",
        ),
    ] {
        let refused = attempt(&output).expect_err("no failure of the selected test alone");
        assert!(
            refused.contains(reports) && refused.contains(unshown),
            "{reports}: {refused}"
        );
    }
    let killed = failure(test, line) + "Terminated\n";
    let refused = attempt(&killed).expect_err("the mark of a killed run");
    assert!(
        refused.contains("whose output does not read as test outcomes: "),
        "{refused}"
    );
    let most = LINE_BOUNDS.0;
    let long = failure(test, line) + &"\u{c}".repeat(most);
    let refused = attempt(&long).expect_err("more lines than the arm reads as outcomes");
    assert!(
        refused.contains(&format!("holds more than {most} lines")),
        "{refused}"
    );
}

/// The rejection is the row's own check's: the identity of a failed attempt and the search for the row's text are two checks of
/// one attempt, so they judge one read of its standard output. An output that changes between
/// the two, as a plant rewrites it here, is judged as it was read: the selected test alone
/// failed in it, with another text than the row's, so the search finds no rejection, whatever
/// the file holds by then. A read behind the plant is refused by the first check, since the
/// output then reports another test as the one that failed.
#[test]
fn a_failed_attempt_is_judged_and_searched_on_one_read_of_its_output() {
    let scratch = Directory::new("row-one-read");
    let [artifacts, tree] = ["artifacts", "tree"].map(|name| scratch.0.join(name));
    let run = artifacts.join("row-1-row");
    fs::create_dir_all(&run).expect("the run directory is made");
    let [stdout, stderr] = STREAMS.map(|stream| run.join(format!("attempt-1.{stream}")));
    fs::write(&stderr, "").expect("the standard error is written");
    let (test, expect) = ("unit::one", "moved by 2");
    let own = failure(test, "the counter stood still");
    fs::write(&stdout, own).expect("the standard output is written");
    let read = Attempt::read(&artifacts).expect("the attempt reads");
    let planted = failure("unit::other", "the counter moved by 2, the statement has 1");
    fs::write(&stdout, planted).expect("the plant rewrites the standard output");
    failed(&read, test).expect("the selected test alone failed in the output that was read");
    let found = stored(&read, &tree, test, expect).expect("the standard error reads");
    assert_eq!(
        found, None,
        "the search reads the output whose one failure the first check judged"
    );
    let again = Attempt::read(&artifacts).expect("the attempt reads again");
    let refused = failed(&again, test).expect_err("another test failed in the planted output");
    let reason = refused.reason().to_string();
    assert!(reason.contains("reports unit::other as failed"), "{reason}");
}

/// The rejection is the row's own check's: the search for the row's text reads the lines of
/// the parser of test outcomes, by which the attempt's one failure was judged, and knows
/// another test's lines by that parser's rules. A line that the harness prints around a
/// failure, behind each line break of the parser's that is no line feed, is a line of its own
/// and no part of the test's line ahead of it. In an attempt that reports a second test, the
/// line by which the output reports that test as passed holds no rejection in any form the
/// parser takes: behind such a line break, behind white space, with a note of a documentation
/// test ahead of its verdict, and as the line that starts the test with its verdict on the
/// next line. The standard error is held to the bound of lines by the same line breaks.
#[test]
fn the_search_reads_the_lines_and_the_outcomes_of_the_parser_that_judged_the_attempt() {
    let scratch = Directory::new("row-parting");
    let [artifacts, tree] = ["artifacts", "tree"].map(|name| scratch.0.join(name));
    let run = artifacts.join("row-1-row");
    fs::create_dir_all(&run).expect("the run directory is made");
    let [stdout, stderr] = STREAMS.map(|stream| run.join(format!("attempt-1.{stream}")));
    fs::write(&stderr, "").expect("the standard error is written");
    let (test, other) = ("unit::one", "unit::other");
    let judged = |output: &str, expect: &str| {
        fs::write(&stdout, output).expect("the standard output is written");
        let read = Attempt::read(&artifacts).expect("the attempt reads");
        failed(&read, test).expect("the selected test alone failed");
        let found = stored(&read, &tree, test, expect);
        found.map_err(|refused| refused.reason().to_string())
    };
    let breaks = [
        "\r", "\r\n", "\u{b}", "\u{c}", "\u{1c}", "\u{1d}", "\u{1e}", "\u{85}", "\u{2028}",
        "\u{2029}",
    ];
    for parted in breaks {
        let note = format!("another step{parted}note: run with the counter moved by 2");
        assert_eq!(
            judged(&failure(test, &note), "moved by 2"),
            Ok(None),
            "the harness's line behind {parted:?}"
        );
        let own = format!("the counter moved by 2{parted}note: run with another setting");
        assert_eq!(
            judged(&failure(test, &own), "moved by 2")
                .as_ref()
                .map(Option::as_deref),
            Ok(Some("the counter moved by 2")),
            "the test's own line ahead of {parted:?}"
        );
    }
    let reported = [
        "test unit::other ... ok".to_owned(),
        " test unit::other ... ok".to_owned(),
        "\u{a0}test unit::other ... ok\t".to_owned(),
        "test unit::other ...\nok".to_owned(),
        "test unit::other ... \n  ok  ".to_owned(),
        "test unit::other - should panic ... ok".to_owned(),
        "test unit::other - compile fail ... ok".to_owned(),
        "test unit::other - compile ... ok".to_owned(),
        "test unit::other ... ignored, a reason".to_owned(),
    ];
    let behind = breaks.iter().skip(2);
    let behind = behind.map(|parted| format!("running 2 tests{parted}test unit::other ... ok"));
    for lines in reported.into_iter().chain(behind) {
        // The summary counts the second test as the harness reports it, passed or ignored: a
        // count beside no name is a refusal of its own.
        let (passed, ignored) = match lines.contains("... ignored") {
            true => (0, 1),
            false => (1, 0),
        };
        let output = format!(
            "\nrunning 2 tests\n{lines}\ntest {test} ... FAILED\n\nfailures:\n    {test}\n\ntest result: FAILED. {passed} passed; 1 failed; {ignored} ignored; 0 measured; 3 filtered out; finished in 0.00s\n\n"
        );
        let refused = judged(&output, other).expect_err("the text stands in another test's line");
        assert!(
            refused.contains("outside that test's own block"),
            "{lines:?}: {refused}"
        );
    }
    let most = LINE_BOUNDS.0;
    fs::write(&stderr, "\u{b}".repeat(most + 1)).expect("the standard error is written");
    let refused = judged(&failure(test, "another text"), "moved by 2");
    let refused = refused.expect_err("a standard error of more lines than the arm reads");
    assert!(
        refused.ends_with(&format!("it holds more than {most} lines")),
        "{refused}"
    );
}

/// The rejection is the row's own check's: where a failed attempt reports a second test, the
/// row's text counts only inside the one block that the header of the selected test's
/// captured output opens, up to the header of another reported test. A line under no such
/// header is one that either test can have printed: on the standard output of a harness that
/// captures nothing, where the test that passed printed it, and on the standard error. A
/// stream that holds that header twice shows no one block, as where the test that passed
/// printed the header's own words ahead of the row's text, and a line behind the header of
/// the other test's captured output is that test's. Each ends the search as a refusal that
/// names the selected test and says that the text stands outside its block. The same lines
/// in an attempt that reports the selected test alone are its own, under no header as well.
#[test]
fn a_text_outside_the_one_block_of_the_selected_test_is_no_rejection_beside_a_second_test() {
    let scratch = Directory::new("row-block");
    let [artifacts, tree] = ["artifacts", "tree"].map(|name| scratch.0.join(name));
    let run = artifacts.join("row-1-row");
    fs::create_dir_all(&run).expect("the run directory is made");
    let [stdout, stderr] = STREAMS.map(|stream| run.join(format!("attempt-1.{stream}")));
    let (test, other, expect) = ("unit::one", "unit::other", "moved by 2");
    let line = "the counter moved by 2";
    let judged = |output: &str, errors: &str| {
        fs::write(&stdout, output).expect("the standard output is written");
        fs::write(&stderr, errors).expect("the standard error is written");
        let read = Attempt::read(&artifacts).expect("the attempt reads");
        failed(&read, test).expect("the selected test alone failed");
        let found = stored(&read, &tree, test, expect);
        found.map_err(|refused| refused.reason().to_string())
    };
    let outcomes = |ran: &str, before: &str| {
        let passed = if ran.is_empty() { 0 } else { 1 };
        format!(
            "\nrunning {} tests\n{before}{ran}test {test} ... FAILED\n\nfailures:\n    {test}\n\ntest result: FAILED. {passed} passed; 1 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n\n",
            passed + 1
        )
    };
    let second = format!("test {other} ... ok\n");
    let printed = format!("{line}\n");
    let outside = |stream: &str| {
        format!(
            "the row's expected text stands in the {stream} of the rerun of unit::one outside that test's own block, the lines behind the one header of its captured output, in an attempt that reports unit::other beside it: it is not shown to be the selected test's own"
        )
    };
    assert_eq!(
        judged(&outcomes(&second, &printed), "another text\n"),
        Err(outside("stdout")),
        "a line of the standard output under no header, beside a second test"
    );
    assert_eq!(
        judged(&outcomes(&second, ""), &printed),
        Err(outside("stderr")),
        "a line of the standard error, beside a second test"
    );
    for (errors, stream) in [
        ("", "standard output"),
        (printed.as_str(), "standard error"),
    ] {
        let before = if errors.is_empty() {
            printed.as_str()
        } else {
            ""
        };
        assert_eq!(
            judged(&outcomes("", before), errors),
            Ok(Some(line.to_owned())),
            "a line of the {stream} under no header, of the selected test alone"
        );
    }
    let captured = harness(other, test, "the counter stood still");
    let shown = format!("successes:\n\n---- {other} stdout ----\n{line}\n\n");
    let forged =
        format!("successes:\n\n---- {other} stdout ----\n---- {test} stdout ----\n{line}\n\n");
    for (ahead, what) in [
        (
            &shown,
            "a line behind the header of the other test's captured output",
        ),
        (
            &forged,
            "a line behind a second header of the selected test's captured output",
        ),
    ] {
        let output = captured.replacen("\nfailures:\n", &format!("\n{ahead}failures:\n"), 1);
        assert_eq!(judged(&output, ""), Err(outside("stdout")), "{what}");
    }
    let own = harness(other, test, line);
    assert_eq!(
        judged(&own, ""),
        Ok(Some(line.to_owned())),
        "a line inside the one block of the selected test"
    );
}

/// The one block of the selected test is its own from its header to the run's summary, and a
/// second test is known by the summary's counts as by a line that names it. A test that the
/// output starts on one line and ends on the next, behind the selected test's outcome,
/// stays the parser's started test up to the next outcome; the header of the selected
/// test's captured output ends its lines, so the block behind that header is searched and a
/// rejection stands. The summary line ends the block: a line that the run prints behind it
/// is none of the selected test's, and the row's text there is refused as outside the block.
/// A summary that counts a passed test which no line names leaves a test whose lines are not
/// told from the selected one's, so the attempt is refused ahead of the search, by the
/// counts and the names that do not agree.
#[test]
fn a_block_ends_at_the_summary_and_a_counted_test_that_no_line_names_is_refused() {
    let scratch = Directory::new("row-block-ends");
    let [artifacts, tree] = ["artifacts", "tree"].map(|name| scratch.0.join(name));
    let run = artifacts.join("row-1-row");
    fs::create_dir_all(&run).expect("the run directory is made");
    let [stdout, stderr] = STREAMS.map(|stream| run.join(format!("attempt-1.{stream}")));
    let (test, other, expect) = ("unit::one", "unit::other", "moved by 2");
    let line = "the counter moved by 2";
    let read = |output: &str| {
        fs::write(&stdout, output).expect("the standard output is written");
        fs::write(&stderr, "").expect("the standard error is written");
        Attempt::read(&artifacts).expect("the attempt reads")
    };
    let judged = |output: &str| {
        let read = read(output);
        failed(&read, test).expect("the selected test alone failed");
        let found = stored(&read, &tree, test, expect);
        found.map_err(|refused| refused.reason().to_string())
    };
    let summary = |passed: u8| {
        format!(
            "test result: FAILED. {passed} passed; 1 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n"
        )
    };
    let block = |text: &str| format!("\nfailures:\n\n---- {test} stdout ----\n{text}\n\n");
    let pending = format!(
        "\nrunning 2 tests\ntest {test} ... FAILED\ntest {other} ...\nok\n{}failures:\n    {test}\n\n{}",
        block(line),
        summary(1)
    );
    assert_eq!(
        judged(&pending),
        Ok(Some(line.to_owned())),
        "a line of the block behind a test that started ahead of the block's header"
    );
    let behind = harness(other, test, "the counter stood still") + line + "\n";
    let refused = judged(&behind).expect_err("a line behind the run's summary");
    assert!(
        refused.contains(" outside that test's own block, "),
        "{refused}"
    );
    let unnamed = format!(
        "\nrunning 2 tests\n{line}\ntest {test} ... FAILED\n\nfailures:\n    {test}\n\n{}",
        summary(1)
    );
    let refused = failed(&read(&unnamed), test).expect_err("a passed test that no line names");
    let refused = refused.reason().to_string();
    assert!(
        refused.contains("counts 1 passed and 0 ignored tests beside the 0 and 0 that it names"),
        "{refused}"
    );
}

/// A selected test can print a nested harness's outcome line to stdout. With zero passes and
/// ignores in the summary, the judge uses the matching line in the selected test's failure
/// block as rejection evidence. The judge refuses the attempt if either summary count
/// exceeds the number of named outcomes of that kind.
#[test]
fn an_outcome_line_that_the_selected_test_prints_names_no_counted_test() {
    let scratch = Directory::new("row-printed-outcome");
    let [artifacts, tree] = ["artifacts", "tree"].map(|name| scratch.0.join(name));
    let run = artifacts.join("row-1-row");
    fs::create_dir_all(&run).expect("the run directory is made");
    let [stdout, stderr] = STREAMS.map(|stream| run.join(format!("attempt-1.{stream}")));
    fs::write(&stderr, "").expect("the standard error is written");
    let (test, inner, expect) = ("unit::one", "unit::inner", "moved by 2");
    let line = "the counter moved by 2";
    let read = |output: &str| {
        fs::write(&stdout, output).expect("the standard output is written");
        Attempt::read(&artifacts).expect("the attempt reads")
    };
    let printed = |verdict: &str, passed: u8, ignored: u8| {
        format!(
            "\nrunning 1 test\ntest {test} ... FAILED\n\nfailures:\n\n---- {test} stdout ----\ntest {inner} ... {verdict}\n{line}\n\n\nfailures:\n    {test}\n\ntest result: FAILED. {passed} passed; 1 failed; {ignored} ignored; 0 measured; 3 filtered out; finished in 0.00s\n\n"
        )
    };
    for verdict in ["ok", "ignored"] {
        let attempt = read(&printed(verdict, 0, 0));
        let judged = failed(&attempt, test).map_err(|refused| refused.reason().to_string());
        assert_eq!(judged, Ok(()), "a printed line that ends in {verdict}");
        let found = stored(&attempt, &tree, test, expect);
        let found = found.map_err(|refused| refused.reason().to_string());
        assert_eq!(found, Ok(Some(line.to_owned())), "{verdict}");
    }
    for (verdict, passed, ignored, counts) in [
        (
            "ok",
            2,
            0,
            "counts 2 passed and 0 ignored tests beside the 1 and 0 that it names",
        ),
        (
            "ignored",
            0,
            2,
            "counts 0 passed and 2 ignored tests beside the 0 and 1 that it names",
        ),
    ] {
        let refused = failed(&read(&printed(verdict, passed, ignored)), test);
        let refused = refused.expect_err("a count above the names");
        let refused = refused.reason().to_string();
        assert!(refused.contains(counts), "{verdict}: {refused}");
    }
}

/// The harness's own outcome line holds no rejection. The parser of test outcomes reads a
/// line less the white space at its ends, so a line that reports the selected test as
/// failed behind a blank, or ahead of one, is the line by which the attempt's one failure was
/// judged and none that the test printed: a row's text that stands in that line alone, as
/// the verdict's own word does, is found in no line of the test's. The same line at a line's
/// first byte holds none either, and neither does a line that the parser takes as that
/// outcome with a text behind its verdict or with the note of a documentation test.
#[test]
fn an_outcome_line_behind_white_space_holds_no_rejection() {
    let scratch = Directory::new("row-outcome-line");
    let [artifacts, tree] = ["artifacts", "tree"].map(|name| scratch.0.join(name));
    let run = artifacts.join("row-1-row");
    fs::create_dir_all(&run).expect("the run directory is made");
    let [stdout, stderr] = STREAMS.map(|stream| run.join(format!("attempt-1.{stream}")));
    fs::write(&stderr, "").expect("the standard error is written");
    let test = "unit::one";
    let judged = |output: &str, expect: &str| {
        fs::write(&stdout, output).expect("the standard output is written");
        let read = Attempt::read(&artifacts).expect("the attempt reads");
        failed(&read, test).expect("the selected test alone failed");
        let found = stored(&read, &tree, test, expect);
        found.map_err(|refused| refused.reason().to_string())
    };
    let own = failure(test, "the counter stood still");
    let reported = format!("\ntest {test} ... FAILED\n");
    assert!(own.contains(&reported), "the fixture's outcome line");
    for spaced in [
        format!("\ntest {test} ... FAILED\n"),
        format!("\n  test {test} ... FAILED\n"),
        format!("\n\u{a0}test {test} ... FAILED\t\n"),
        format!("\ntest {test} ... FAILED  \n"),
        format!("\ntest {test} ... FAILED, x\n"),
        format!("\ntest {test} - compile fail ... FAILED\n"),
    ] {
        let output = own.replacen(&reported, &spaced, 1);
        for expect in ["FAILED", "... FAILED"] {
            assert_eq!(judged(&output, expect), Ok(None), "{spaced:?}: {expect}");
        }
    }
}

/// A failed attempt's streams are read through the verifier's bounded reader, by their names
/// below the artifacts directory with no link followed. A line of the test's output that holds
/// the row's text is found; a stream past the bound is refused unread; and a link in a
/// stream's place is refused, where a read by path would follow it to a file outside the run
/// and find the row's text there. A FIFO in a stream's place is refused with no wait for a
/// writer, and so is a link in the run directory's place. A stream of more lines than the
/// reader of an expected failure text is handed is refused, and so is a line with the row's
/// text that is longer than a detail holds. A standard error past the bound is refused behind
/// a standard output that holds no such line, and a link in the artifacts directory's own
/// place is refused, where a listing by path would follow it to a run elsewhere. The case
/// writes a stream past the bound only where the soft limit of a file's size admits one.
#[test]
fn a_stream_past_the_bound_or_behind_a_link_is_no_output_the_arm_searches() {
    let scratch = Directory::new("row-streams");
    let past = usize::try_from(STREAM_LIMIT).expect("the bound is a size") + 1;
    crate::fixtures::fits(past).expect("the soft RLIMIT_FSIZE admits a stream past the bound");
    let [artifacts, tree] = ["artifacts", "tree"].map(|name| scratch.0.join(name));
    let run = artifacts.join("row-1-row");
    fs::create_dir_all(&run).expect("the run directory is made");
    let [stdout, stderr] = STREAMS.map(|stream| run.join(format!("attempt-1.{stream}")));
    let (test, expect) = ("unit::one", "moved by 2");
    let rejection = failure(test, "the counter moved by 2, the statement has 1");
    fs::write(&stdout, &rejection).expect("the standard output is written");
    fs::write(&stderr, "").expect("the standard error is written");
    let found = searched(&artifacts, &tree, test, expect).expect("both streams read");
    let line = "the counter moved by 2, the statement has 1";
    assert_eq!(found.as_deref(), Some(line));
    fs::write(&stdout, vec![b'x'; past]).expect("a long standard output is written");
    let refused = searched(&artifacts, &tree, test, expect).expect_err("a stream past the bound");
    let reason = refused.reason().to_string();
    assert!(reason.contains("it holds more than "), "{reason}");
    let planted = scratch.0.join("planted.txt");
    fs::write(&planted, &rejection).expect("a file outside the run is written");
    fs::write(&stdout, "").expect("the standard output is emptied");
    fs::remove_file(&stderr).expect("the standard error is removed");
    std::os::unix::fs::symlink(&planted, &stderr).expect("a link takes its place");
    let refused =
        searched(&artifacts, &tree, test, expect).expect_err("a link in a stream's place");
    let reason = refused.reason().to_string();
    assert!(reason.contains("is a symbolic link"), "{reason}");
    let refusal = |what: &str| {
        let refused = searched(&artifacts, &tree, test, expect).expect_err(what);
        refused.reason().to_string()
    };
    fs::remove_file(&stderr).expect("the link is removed");
    let made = std::process::Command::new("mkfifo").arg(&stderr).status();
    assert!(made.expect("mkfifo starts").success());
    let reason = refusal("a FIFO in a stream's place, read with no wait for a writer");
    assert!(reason.contains("it is no regular file"), "{reason}");
    fs::remove_file(&stderr).expect("the FIFO is removed");
    fs::write(&stderr, "").expect("the standard error is written");
    fs::write(&stdout, &rejection).expect("the standard output is written");
    let moved = scratch.0.join("moved");
    fs::rename(&run, &moved).expect("the run directory moves");
    std::os::unix::fs::symlink(&moved, &run).expect("a link takes the run directory's place");
    let reason = refusal("a link in the run directory's place");
    assert!(reason.contains("is a symbolic link"), "{reason}");
    fs::remove_file(&run).expect("the link is removed");
    fs::rename(&moved, &run).expect("the run directory moves back");
    let (most, longest) = LINE_BOUNDS;
    fs::write(&stdout, "\n".repeat(most + 1)).expect("many lines are written");
    let reason = refusal("a stream past the bound of its lines");
    assert!(
        reason.ends_with(&format!("it holds more than {most} lines")),
        "{reason}"
    );
    let line = format!("the counter moved by 2 {}", "x".repeat(longest));
    fs::write(&stdout, failure(test, &line)).expect("a long line is written");
    let reason = refusal("a line past the bound of a detail");
    assert!(
        reason.contains(&format!("is longer than {longest} bytes")),
        "{reason}"
    );
    let summary = failure(test, "another text");
    fs::write(&stdout, summary).expect("a short standard output is written");
    fs::write(&stderr, vec![b'x'; past]).expect("a long standard error is written");
    let reason = refusal("a standard error past the bound behind a short standard output");
    assert!(reason.contains("it holds more than "), "{reason}");
    fs::write(&stderr, "").expect("the standard error is emptied");
    fs::write(&stdout, &rejection).expect("the standard output is written");
    let elsewhere = scratch.0.join("elsewhere");
    fs::rename(&artifacts, &elsewhere).expect("the artifacts directory moves");
    std::os::unix::fs::symlink(&elsewhere, &artifacts).expect("a link takes its place");
    let reason = refusal("a link in the artifacts directory's place");
    assert!(reason.contains("is no directory"), "{reason}");
}

/// The rejection is the row's own check's: a rejection's line holds the row's text whole in a part of the line that the detail
/// keeps. A line that holds the text only inside the worktree's path, which the detail cuts,
/// and again only across the place of that cut, where the two parts beside the path spell it
/// together, is no rejection: the test printed the text in no part of its line. A line that
/// holds the text beside such a path is one, published without the path.
#[test]
fn a_text_spelled_across_the_cut_of_the_copy_s_path_is_no_rejection() {
    let scratch = Directory::new("row-cut");
    let [artifacts, tree] = ["artifacts", "tree"].map(|name| scratch.0.join(name));
    let run = artifacts.join("row-1-row");
    fs::create_dir_all(&run).expect("the run directory is made");
    let [stdout, stderr] = STREAMS.map(|stream| run.join(format!("attempt-1.{stream}")));
    fs::write(&stderr, "").expect("the standard error is written");
    let (test, expect) = ("unit::one", "tree");
    let across = format!("tr{}/ee", tree.display());
    fs::write(&stdout, failure(test, &across)).expect("the standard output is written");
    let found = searched(&artifacts, &tree, test, expect).expect("both streams read");
    assert_eq!(
        found, None,
        "the text stands in the cut path and across the cut alone"
    );
    let beside = format!("the tree at {}/src moved", tree.display());
    fs::write(&stdout, failure(test, &beside)).expect("the standard output is written");
    let found = searched(&artifacts, &tree, test, expect).expect("both streams read");
    assert_eq!(found.as_deref(), Some("the tree at src moved"));
}

/// The arm reads the supervisor's outcome for a child as one of three: the child ran and is
/// gone (its exit, or a signal that stopped it where its leader reads as exited or reaped
/// behind the stop), no child ran (a failed spawn, a refusal ahead of it), or the child was
/// not seen to stop: every fault of the supervisor, a failed stop of the group among them,
/// and an interruption behind which the leader still runs or its state cannot be read. The
/// arm settles a child that never ran as a refusal behind which the copy is removed, and a
/// child that was not seen to stop as a refusal that names the copy, which is kept: it holds
/// its files and stays a worktree, and the refusal's own words clear it. Where the build's
/// directory is one another user can write, no copy is made, and the case ends behind the
/// outcomes.
#[test]
fn a_child_not_seen_to_stop_keeps_its_copy_and_one_that_never_ran_does_not() {
    let gone = || Some(Ok(Leader::Reaped));
    let ended = held(Ok(Supervised::Exited(3)), None, gone());
    assert_eq!(ended, Held::Ended(Ended::Exit(3)));
    let spawn = std::io::Error::from_raw_os_error(libc::ENOENT);
    let unstarted = held(Ok(Supervised::Unstarted(spawn)), None, None);
    assert!(matches!(unstarted, Held::Unstarted(_)), "{unstarted:?}");
    let refused = |code: i32, reason: &str| Stop::Refused {
        code,
        reason: Text::from(reason),
    };
    let interrupted = || Err(refused(INTERRUPTED, "interrupted by signal 15"));
    for leader in [gone(), Some(Ok(Leader::Exited)), None] {
        let stopped = held(interrupted(), Some(15), leader);
        assert_eq!(stopped, Held::Ended(Ended::Signal(15)));
    }
    let unread = std::io::Error::from_raw_os_error(libc::EACCES);
    for leader in [Ok(Leader::Running), Err(unread)] {
        let running = held(interrupted(), Some(15), Some(leader));
        assert!(matches!(running, Held::Unconfirmed(_)), "{running:?}");
    }
    let ahead = held(
        Err(refused(REJECTED, "the artifact directory refused a")),
        None,
        None,
    );
    assert!(matches!(ahead, Held::Unstarted(_)), "{ahead:?}");
    let fault = Stop::Fault(Text::from("supervise: the group of 7 cannot be stopped"));
    let unconfirmed = held(Err(fault), Some(15), Some(Ok(Leader::Running)));
    assert!(
        matches!(unconfirmed, Held::Unconfirmed(_)),
        "a fault of the supervisor does not show that the child is gone: {unconfirmed:?}"
    );

    let repository = repository("row-kept", &[("a.txt", b"a\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let Some(scratch) = Temporary::private("row-kept-tmp-") else {
        return;
    };
    let mut environ = tracked_tree::environ();
    environ::set(&mut environ, "TMPDIR", scratch.0.clone().into());
    let copies = || {
        fs::read_dir(&scratch.0)
            .expect("the directory lists")
            .count()
    };
    let never = Scratch::within(top, &environ, &head, |copy| {
        settled(copy, "lane-0", Held::Unstarted("no such program".into()))
    });
    let reason = never.expect_err("a child that never ran");
    assert_eq!(
        reason.reason().to_string(),
        "lane-0 did not run: no such program"
    );
    assert_eq!(copies(), 0, "the copy of a child that never ran is removed");
    let mut made = None;
    let ended = Scratch::within(top, &environ, &head, |copy| {
        made = Some(copy.tree());
        settled(copy, "lane-0", unconfirmed)
    });
    let tree = made.expect("the copy was made");
    let reason = ended.expect_err("the run ends as a refusal");
    let reason = reason.reason().to_string();
    let directory = tree.parent().expect("the copy's directory");
    assert!(
        reason.starts_with("lane-0 was not seen to stop: ")
            && reason.contains(&format!("the scratch copy {} is kept", directory.display())),
        "{reason}"
    );
    assert!(
        tree.join("a.txt").is_file(),
        "the kept copy holds its files"
    );
    let listed = |top: &Path| {
        let listed = tracked_tree::git(top, &["worktree", "list", "--porcelain"]).stdout;
        String::from_utf8_lossy(&listed)
            .matches("worktree ")
            .count()
    };
    assert_eq!(listed(top), 2, "the kept copy stays a worktree");
    let place = tree.to_str().expect("the copy's path is UTF-8");
    tracked_tree::git(top, &["worktree", "remove", "--force", "--force", place]);
    assert_eq!(listed(top), 1, "the refusal's own words clear the copy");
}

/// The reproducer takes `lib` as a package's library and every other target as an integration
/// test of the package, and it finds a library's test executable among a build's artifacts by
/// the target kind `lib` alone. Of a package's targets the mutant run therefore takes a
/// library whose kinds hold `lib`, beside another crate type or alone, and its integration
/// tests by their names; a library of another crate type alone (a procedural macro, an
/// `rlib`), a binary, an example, a bench, a build script, the library under its own name, a
/// target the package lacks and a package Cargo does not list are each refused with the
/// package, the target and the reason.
#[test]
fn the_mutant_run_takes_a_library_or_an_integration_test_and_no_other_kind_of_target() {
    let listing = crate::json::parse(
        r#"{"packages": [
            {"name": "replay", "targets": [
                {"kind": ["lib"], "name": "replay"},
                {"kind": ["bin"], "name": "replay-tool"},
                {"kind": ["test"], "name": "replay_it"},
                {"kind": ["example"], "name": "shown"},
                {"kind": ["bench"], "name": "timed"},
                {"kind": ["custom-build"], "name": "build-script-build"}]},
            {"name": "macros", "targets": [{"kind": ["proc-macro"], "name": "macros"}]},
            {"name": "plain", "targets": [{"kind": ["rlib"], "name": "plain"}]},
            {"name": "both", "targets": [{"kind": ["cdylib", "lib"], "name": "both"}]},
            {"name": "tool", "targets": [{"kind": ["bin"], "name": "tool"}]}]}"#,
    )
    .expect("the listing is JSON");
    for (package, target) in [("replay", "lib"), ("replay", "replay_it"), ("both", "lib")] {
        assert_eq!(
            unrerunnable(&listing, package, target),
            None,
            "{package} {target}"
        );
    }
    for (package, target, reason) in [
        (
            "replay",
            "build-script-build",
            "the target build-script-build of the package replay is a custom-build target: ",
        ),
        (
            "replay",
            "replay-tool",
            "the target replay-tool of the package replay is a bin target: ",
        ),
        (
            "replay",
            "shown",
            "the target shown of the package replay is a example target: ",
        ),
        (
            "replay",
            "timed",
            "the target timed of the package replay is a bench target: ",
        ),
        (
            "replay",
            "replay",
            "the target replay of the package replay is a lib target: ",
        ),
        (
            "replay",
            "absent",
            "the package replay holds no integration test absent: ",
        ),
        (
            "tool",
            "lib",
            "the package tool holds no library of the kind lib, ",
        ),
        (
            "macros",
            "lib",
            "the package macros holds no library of the kind lib, ",
        ),
        (
            "plain",
            "lib",
            "the package plain holds no library of the kind lib, ",
        ),
        (
            "tool",
            "tool",
            "the target tool of the package tool is a bin target: ",
        ),
        (
            "other",
            "lib",
            "cargo metadata lists no package other of the judged commit",
        ),
    ] {
        let refused = unrerunnable(&listing, package, target).unwrap_or_default();
        assert!(refused.starts_with(reason), "{package} {target}: {refused}");
    }
    let empty = crate::json::parse("{}").expect("an object");
    let refused = unrerunnable(&empty, "replay", "lib").unwrap_or_default();
    assert!(
        refused.starts_with("cargo metadata lists no package replay"),
        "{refused}"
    );
}

/// A lane's run reports a target's outcomes under the name of its test executable, the
/// target's own name with `_` for each `-`. A judge's `lib` is the package's library target
/// under that library's own name, of whatever library kind, a procedural macro among them,
/// and whatever the package's name; every other word is the package's target of that literal
/// name. A `lib` judge on a package that holds a binary alone, a word that spells an
/// underscored target with a dash or a dashed one with an underscore, and a package Cargo
/// does not list are refused with the package, the target and what the package holds; so is
/// the library named by its own name, which a run does not tell from `lib`. A run names a
/// target by its executable alone and holds the outcomes of two executables of one name as
/// one target's: a `lib` judge is refused where a binary or an integration test of the
/// package that Cargo tests bears the library's name, and taken where Cargo's metadata
/// states that target as not tested, so that no executable of it runs.
#[test]
fn a_judge_s_target_is_the_judged_commit_s_by_its_kind_and_its_literal_name() {
    let listing = crate::json::parse(
        r#"{"packages": [
            {"name": "replay", "targets": [
                {"kind": ["lib"], "name": "replay"},
                {"kind": ["bin"], "name": "replay-tool"},
                {"kind": ["test"], "name": "replay_it"}]},
            {"name": "replay-aws", "targets": [
                {"kind": ["lib"], "name": "aws_core"},
                {"kind": ["test"], "name": "replay_aws"},
                {"kind": ["test"], "name": "owner-cli"}]},
            {"name": "macros", "targets": [{"kind": ["proc-macro"], "name": "macros"}]},
            {"name": "twin", "targets": [
                {"kind": ["lib"], "name": "twin", "test": true},
                {"kind": ["bin"], "name": "twin", "test": true}]},
            {"name": "quiet", "targets": [
                {"kind": ["lib"], "name": "quiet", "test": true},
                {"kind": ["bin"], "name": "quiet", "test": false}]},
            {"name": "paired", "targets": [
                {"kind": ["lib"], "name": "paired_core", "test": true},
                {"kind": ["test"], "name": "paired-core", "test": true}]},
            {"name": "tool", "targets": [{"kind": ["bin"], "name": "tool"}]}]}"#,
    )
    .expect("the listing is JSON");
    for (package, target, own) in [
        ("replay", "lib", "replay"),
        ("replay", "replay_it", "replay_it"),
        ("replay", "replay-tool", "replay_tool"),
        ("replay-aws", "lib", "aws_core"),
        ("replay-aws", "replay_aws", "replay_aws"),
        ("replay-aws", "owner-cli", "owner_cli"),
        ("macros", "lib", "macros"),
        ("quiet", "lib", "quiet"),
        ("tool", "tool", "tool"),
    ] {
        let named = borne(&listing, package, target);
        let named = named.map_err(|refused| refused.reason().to_string());
        assert_eq!(named.as_deref(), Ok(own), "{package} {target}");
    }
    let lacks = "the package holds no such target at the judged commit; it holds ";
    let apart = "a run tells no target of the library's own name from the library";
    let twins = "the package holds more than one tested target whose executable bears the name ";
    for (package, target, why) in [
        ("tool", "lib", format!("{lacks}tool (bin)")),
        (
            "replay",
            "replay-it",
            format!("{lacks}replay (lib), replay-tool (bin), replay_it (test)"),
        ),
        ("replay", "replay_tool", lacks.to_owned()),
        ("replay-aws", "owner_cli", lacks.to_owned()),
        ("replay", "replay", apart.to_owned()),
        ("replay-aws", "aws-core", apart.to_owned()),
        ("twin", "lib", format!("{twins}twin")),
        ("paired", "lib", format!("{twins}paired_core")),
        ("paired", "paired-core", apart.to_owned()),
        ("quiet", "quiet", apart.to_owned()),
        (
            "other",
            "lib",
            "cargo metadata lists no package other of the judged commit".to_owned(),
        ),
    ] {
        let refused = borne(&listing, package, target).expect_err("no target of the commit");
        let reason = refused.reason().to_string();
        let names =
            format!("the lane's run names no one target for the judge's {package} {target}: ");
        assert!(
            reason.starts_with(&names) && reason.contains(&why),
            "{reason}"
        );
    }
}

/// A row's exact test is credited only by a run of its own package's target, and a run
/// names an executable with no package. So a judge's target is refused where a tested
/// target of another package of the listing bears its executable's name, with both packages
/// and the name: an integration test of the name, the judge's own built under a feature
/// alone or under none; a binary whose name holds a `_` for the judge's `-`; and a library
/// beside an integration test, from either side. A target of the name that the other
/// package states as not tested runs no executable and refuses nothing, and neither do
/// targets of other names.
#[test]
fn a_judge_s_target_bears_an_executable_s_name_that_no_other_package_of_the_listing_bears() {
    let listing = crate::json::parse(
        r#"{"packages": [
            {"name": "replay", "targets": [
                {"kind": ["lib"], "name": "replay"},
                {"kind": ["test"], "name": "smoke", "required-features": ["slow"]},
                {"kind": ["test"], "name": "dashed-it"},
                {"kind": ["test"], "name": "quiet_it"},
                {"kind": ["test"], "name": "guest_core"},
                {"kind": ["test"], "name": "replay_it"}]},
            {"name": "guest", "targets": [
                {"kind": ["lib"], "name": "guest_core"},
                {"kind": ["test"], "name": "smoke"},
                {"kind": ["bin"], "name": "dashed_it"},
                {"kind": ["test"], "name": "quiet_it", "test": false},
                {"kind": ["test"], "name": "guest_it"}]},
            {"name": "third", "targets": [{"kind": ["test"], "name": "smoke"}]}]}"#,
    )
    .expect("the listing is JSON");
    for (package, target, own) in [
        ("replay", "lib", "replay"),
        ("replay", "quiet_it", "quiet_it"),
        ("replay", "replay_it", "replay_it"),
        ("guest", "guest_it", "guest_it"),
    ] {
        let named = borne(&listing, package, target);
        let named = named.map_err(|refused| refused.reason().to_string());
        assert_eq!(named.as_deref(), Ok(own), "{package} {target}");
    }
    for (package, target, other, own) in [
        ("replay", "smoke", "guest", "smoke"),
        ("guest", "smoke", "replay", "smoke"),
        ("third", "smoke", "replay", "smoke"),
        ("replay", "dashed-it", "guest", "dashed_it"),
        ("guest", "dashed_it", "replay", "dashed_it"),
        ("replay", "guest_core", "guest", "guest_core"),
        ("guest", "lib", "replay", "guest_core"),
    ] {
        let refused = borne(&listing, package, target).expect_err("a name of two packages");
        let reason = refused.reason().to_string();
        let names = format!(
            "the lane's run names no one target for the judge's {package} {target}: the packages {package} and {other} each hold a tested target whose executable bears the name {own}, "
        );
        assert!(reason.starts_with(&names), "{reason}");
    }
}

/// The inventory lists a record's test under the name of a test executable, which tells no
/// library from an integration test of that name and holds a `_` for each `-`. The reproducer
/// takes the test in the one tested target of its package that bears the name, read of the
/// judged commit: a library as `lib`, whatever its name and its package's, and an integration
/// test by the name its manifest writes, the dashed one among them; the words stand in the
/// tests' order. A name that no tested target of the package bears, or that two bear, a
/// binary, a library of another kind than `lib`, a target named `lib` that is no library and
/// a package Cargo does not list are refused with the package, the test and the name.
#[test]
fn a_record_s_test_is_rerun_in_the_one_target_of_its_package_that_bears_the_inventory_s_name() {
    let listing = crate::json::parse(
        r#"{"packages": [
            {"name": "replay", "targets": [
                {"kind": ["lib"], "name": "replay_core"},
                {"kind": ["test"], "name": "replay"},
                {"kind": ["test"], "name": "dash-it"},
                {"kind": ["bin"], "name": "replay-tool"},
                {"kind": ["test"], "name": "quiet", "test": false}]},
            {"name": "plain", "targets": [
                {"kind": ["lib"], "name": "plain"},
                {"kind": ["test"], "name": "plain_it"}]},
            {"name": "twin", "targets": [
                {"kind": ["lib"], "name": "twin_core"},
                {"kind": ["test"], "name": "twin-core"}]},
            {"name": "macros", "targets": [{"kind": ["proc-macro"], "name": "macros"}]},
            {"name": "odd", "targets": [
                {"kind": ["lib"], "name": "odd"},
                {"kind": ["test"], "name": "lib"}]}]}"#,
    )
    .expect("the listing is JSON");
    let rerun = |package, target| Rerun {
        package,
        target,
        test: "unit::one",
    };
    let taken = [
        ("replay", "replay_core", "lib"),
        ("replay", "replay", "replay"),
        ("replay", "dash_it", "dash-it"),
        ("plain", "plain", "lib"),
        ("plain", "plain_it", "plain_it"),
        ("odd", "odd", "lib"),
    ];
    let tests: Vec<_> = taken
        .iter()
        .map(|(package, own, _)| rerun(package, own))
        .collect();
    let words = worded(&listing, &tests).map_err(|refused| refused.reason().to_string());
    let expected: Vec<String> = taken.iter().map(|(.., word)| (*word).to_owned()).collect();
    assert_eq!(words, Ok(expected));
    let names = |package: &str, own: &str| {
        format!(
            "the reproducer takes no one target of {package} for the test unit::one, which scripts/test-inventory.json lists under {own}: "
        )
    };
    let none = "0 tested targets of the package bear that executable's name at the judged commit, not one; it holds replay_core (lib), replay (test), dash-it (test), replay-tool (bin)";
    for (package, own, why) in [
        (
            "replay",
            "gone",
            format!("{}{none}", names("replay", "gone")),
        ),
        (
            "replay",
            "quiet",
            format!("{}{none}", names("replay", "quiet")),
        ),
        (
            "replay",
            "dash-it",
            format!("{}{none}", names("replay", "dash-it")),
        ),
        (
            "twin",
            "twin_core",
            format!(
                "{}2 tested targets of the package bear that executable's name",
                names("twin", "twin_core")
            ),
        ),
        (
            "odd",
            "lib",
            format!(
                "{}the target of that name is no library",
                names("odd", "lib")
            ),
        ),
        (
            "other",
            "other",
            format!(
                "{}cargo metadata lists no package other of the judged commit",
                names("other", "other")
            ),
        ),
        (
            "replay",
            "replay_tool",
            "the target replay-tool of the package replay is a bin target: ".to_owned(),
        ),
        (
            "macros",
            "macros",
            "the package macros holds no library of the kind lib, ".to_owned(),
        ),
    ] {
        let refused = worded(&listing, &[rerun("plain", "plain"), rerun(package, own)]);
        let reason = refused.expect_err("no one target the reproducer takes");
        let reason = reason.reason().to_string();
        assert!(reason.starts_with(&why), "{package} {own}: {reason}");
    }
}

/// The selections by which a mutant's rerun builds the workspace's library tests are the
/// lane's own. The case reads the checkout's lane script by its words, with no reader of the
/// arm's: each array stands there with exactly the words that the arm reads of it, the lane
/// builds the two by the arm's words of a build and in the arm's order, the first array
/// leaves the tools crate out and the second does not, and the second leaves out nothing
/// that the first keeps, so that the second build finds the first's targets built.
#[test]
fn a_rerun_s_two_builds_of_library_tests_are_the_lane_script_s_own() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let script = fs::read_to_string(top.join(LANE_SCRIPT)).expect("the lane script reads");
    let words: Vec<&str> = script
        .split_whitespace()
        .filter(|word| *word != "\\")
        .collect();
    let words = format!(" {} ", words.join(" "));
    let cargo = format!(
        "\"${{STABLE_CARGO[@]}}\" {})",
        LIBRARY_BUILD[1..5].join(" ")
    );
    assert!(words.contains(&cargo), "the lane builds by: {cargo}");
    let mut members = Vec::new();
    let mut behind = 0;
    for name in LIBRARY_SELECTIONS {
        let read = excluded(&script, name).expect("the script states the selection");
        let stated = format!(" {name}=({}) ", read.join(" "));
        assert!(words.contains(&stated), "the script holds: {stated}");
        let built = format!(
            " \"${{built[@]}}\" {} \"${{{name}[@]}}\" ",
            LIBRARY_BUILD[5]
        );
        let at = words[behind..].find(&built);
        behind += at.unwrap_or_else(|| panic!("the lane builds, in order: {built}"));
        let names: Vec<&str> = read.chunks(2).map(|pair| pair[1]).collect();
        members.push(names);
    }
    let [first, second] = &members[..] else {
        panic!("two selections");
    };
    assert!(first.contains(&"kestrike-tools") && !second.contains(&"kestrike-tools"));
    assert!(!first.contains(&"kestrike") && !second.is_empty());
    assert!(second.iter().all(|member| first.contains(member)));
}

/// An array of the lane's script is read where it opens a line, through its closing
/// parenthesis, as pairs of `--exclude` and a member's name, and as nothing else. Each
/// expected list is written here. The table rejects a reader that takes the array of a
/// longer name, one that takes the array's first line alone, and one that hands Cargo a word
/// that is no member's name.
#[test]
fn a_selection_is_the_pairs_of_one_array_that_opens_a_line_of_the_script() {
    let both = "  library=(--exclude one --exclude two-b\n    --exclude three_c)\n  tools_library=(--exclude one)\n";
    for (script, name, wanted) in [
        (
            both,
            "library",
            Some("--exclude one --exclude two-b --exclude three_c"),
        ),
        (both, "tools_library", Some("--exclude one")),
        ("library=()\n", "library", Some("")),
        ("  tools_library=(--exclude one)\n", "library", None),
        ("  local library=(--exclude one)\n", "library", None),
        ("  library=(--exclude one\n", "library", None),
        ("  library=(one)\n", "library", None),
        ("  library=(--exclude)\n", "library", None),
        ("  library=(--exclude one two)\n", "library", None),
        ("  library=(--exclude --exclude)\n", "library", None),
        ("  library=(--exclude \"${others[@]}\")\n", "library", None),
        ("  library=(--exclude $(members))\n", "library", None),
    ] {
        let read = excluded(script, name).map(|words| words.join(" "));
        match (read, wanted) {
            (Ok(read), Some(wanted)) => assert_eq!(read, wanted, "{script:?}"),
            (Err(refused), None) => {
                let reason = refused.reason().to_string();
                let stated = format!("states no array {name} of --exclude and a member's name");
                assert!(reason.contains(&stated), "{script:?}: {reason}");
            }
            (read, wanted) => panic!("{script:?}: {:?}, wanted {wanted:?}", read.ok()),
        }
    }
}

/// The reader reports a missing error stream or a link as unread.
#[test]
fn the_first_step_s_error_stream_is_told_by_its_last_line_or_as_empty_or_as_unread() {
    let scratch = Directory::new("row-first-step");
    let stream = scratch.0.join("lane-0.stderr");
    let ended = "the lane's first step ended its error stream with: ";
    fs::write(
        &stream,
        "the lane starts\nline 594: X: unbound variable\r\n \n\n",
    )
    .expect("the stream is written");
    assert_eq!(
        first_ended(&scratch.0),
        format!("{ended}\"line 594: X: unbound variable\"")
    );
    fs::write(&stream, format!("a line\n{}\n", "x".repeat(300))).expect("a long line is written");
    assert_eq!(
        first_ended(&scratch.0),
        format!("{ended}\"{}\" and 44 more bytes", "x".repeat(256))
    );
    for blank in ["", " \n\t\n"] {
        fs::write(&stream, blank).expect("a blank stream is written");
        assert_eq!(
            first_ended(&scratch.0),
            "the lane's first step wrote nothing to its error stream"
        );
    }
    let unread = "the error stream of the lane's first step could not be read: ";
    fs::remove_file(&stream).expect("the stream is removed");
    let absent = first_ended(&scratch.0);
    assert!(absent.starts_with(unread), "{absent}");
    let elsewhere = scratch.0.join("elsewhere.txt");
    fs::write(&elsewhere, "a line of another file\n").expect("a file beside it is written");
    std::os::unix::fs::symlink(&elsewhere, &stream).expect("a link stands at the stream's name");
    let linked = first_ended(&scratch.0);
    assert!(linked.starts_with(unread), "{linked}");
    assert!(!linked.contains("a line of another file"), "{linked}");
}

/// Cargo's metadata whose parse finds no room is a crash of the read, which names the
/// reservation, and no listing without the judged commit's packages. `metadata` is the one
/// reader of what Cargo printed. The output holds 16,384 packages. Under the thread's limit
/// the reader is refused the one reservation that takes the array past 4,096 values, room for
/// one more value, and with the limit lifted the same output is the listing. The control is
/// an output that is no JSON ahead of its wide array, which is the parser's refusal under the
/// limit, on no refused request, and without it. A reader on the parser that takes no refusal
/// ends the test executable at the refused reservation, through the allocation error handler.
/// The crash carries the mark of a refused reservation (`Fault::found_no_room`); a reader
/// that builds its crash with no mark fails. The control is no fault, so it has no mark to
/// hold.
#[test]
fn a_listing_of_cargo_whose_parse_finds_no_room_is_a_crash_of_the_read_and_no_empty_listing() {
    use super::super::test_support::{ROOM, no_room, wide};
    use crate::heap::{limited, refusals};

    let printed = |first: &str| format!(r#"{{"packages": {}}}"#, wide(first, "0"));
    let read = |printed: &str| {
        let parsed = super::metadata(printed.as_bytes());
        parsed
            .map(|parsed| parsed.is_ok())
            .map_err(|fault| (fault.to_string(), fault.found_no_room()))
    };

    let valid = printed("0");
    let fault = format!(
        "Crash: cargo metadata printed an output whose read found no room: {}",
        no_room(&valid)
    );
    let under = refusals(|| limited(ROOM, || read(&valid)));
    assert_eq!(under, (Err((fault, true)), 1));
    assert_eq!(read(&valid), Ok(true));

    let no_json = printed("nope");
    let under = refusals(|| limited(ROOM, || read(&no_json)));
    assert_eq!(under, (Ok(false), 0));
    assert_eq!(read(&no_json), Ok(false));
}

/// The commit that the receipt of the stopped run names.
const JUDGED: &str = "0123456789abcdef0123456789abcdef01234567";
/// The reason of the report that the suite's own judge saves for the run it turns down.
const TURNED_DOWN: &str = "the selection judge turned the run down";
/// `credit`'s words ahead of its reason for a record of the test processes that it refuses.
const PROCESS_GAP: &str =
    "no peak-rss.txt that the receipt binds shows each library test process within its bounds";

/// A target that the declared inventory's ordinary crates declare, with the tests that its
/// crate requires of it, the modules that the crate requires a test of and the tests that it
/// declares ignored.
type Declared<'a> = (&'a str, [Vec<&'a str>; 3]);

/// `declared` is each target of the declared inventory's ordinary crates, in the inventory's
/// order.
fn declared<'a>(checkout: &'a Checkout<'_>) -> Vec<Declared<'a>> {
    fn below<'a>(members: Option<&'a Value>, name: &str) -> Option<&'a Value> {
        match members {
            Some(Value::Object(members)) => members.get(name),
            _ => None,
        }
    }
    let names = |names: Option<&'a Value>| texts(names).unwrap_or_default();
    let ordinary = below(Some(&checkout.inventory), "ordinary");
    let Some(Value::Object(ordinary)) = ordinary else {
        panic!("the declared inventory holds no ordinary crates");
    };
    let mut targets = Vec::new();
    for (_, krate) in ordinary.iter() {
        let krate = Some(krate);
        for target in names(below(krate, "targets")) {
            let required = below(below(krate, "required"), target);
            let ignored = names(below(below(krate, "ignored"), target));
            let tests = names(below(required, "tests"));
            targets.push((target, [tests, names(below(required, "modules")), ignored]));
        }
    }
    targets
}

/// `holder` is the target under which a run of the workspace lane reports `test`: the one
/// target of `declared` whose required tests hold it, and `None` where none or several do.
fn holder<'a>(declared: &[Declared<'a>], test: &str) -> Option<&'a str> {
    let mut holders = declared
        .iter()
        .filter(|(_, [tests, ..])| tests.contains(&test));
    match (holders.next(), holders.next()) {
        (Some((holder, _)), None) => Some(*holder),
        _ => None,
    }
}

/// `processes` is the name of each test process that `script`, the lane's script, lists in
/// `UNIT_TEST_PROCESSES`: the target's name ahead of the pattern of its executable's hash.
fn processes(script: &str) -> Vec<&str> {
    let listed = script
        .lines()
        .find_map(|line| line.strip_prefix("UNIT_TEST_PROCESSES=("))
        .expect("the script lists its test processes");
    let names = listed.split('\'').skip(1).step_by(2);
    let names = names.map(|pattern| pattern.strip_suffix("-[0-9a-f]+"));
    let names: Option<Vec<&str>> = names.collect();
    names.expect("a process is a target's name and a hash")
}

/// `singles` is two records of the workspace lane, each with its id and its test, picked by
/// the program that holds the test: of the records that hold one test and no control, in
/// the catalog's order, the first whose test stands under a test process that the lane's
/// script lists, and the first whose test stands under another of those processes. A row
/// over one of them rests on that one test's outcome.
fn singles(checkout: &Checkout<'_>) -> [(String, String); 2] {
    let script = fs::read_to_string(checkout.top.join(LANE_SCRIPT)).expect("the lane's script");
    let (names, declared) = (processes(&script), declared(checkout));
    let single = |record: &Value| {
        let Value::Object(record) = record else {
            return None;
        };
        let bare = matches!(record.get("controls"), Some(Value::Array(none)) if none.is_empty());
        match texts(record.get("tests"))?[..] {
            [test] if bare && text(record, "job") == Some(WORKSPACE) => {
                let holder = holder(&declared, test)?;
                Some((text(record, "id")?.to_owned(), test.to_owned(), holder))
            }
            _ => None,
        }
    };
    let records = records_of(&checkout.catalog).expect("the catalog lists its records");
    let held: Vec<_> = records.iter().filter_map(single).collect();
    let first = held.iter().find(|(.., holder)| names.contains(holder));
    let (passed, ok, passing) = first.expect("a record whose test a listed process holds");
    let second = held
        .iter()
        .find(|(.., holder)| holder != passing && names.contains(holder));
    let (failed, red, _) = second.expect("a record whose test another listed process holds");
    [(passed.clone(), ok.clone()), (failed.clone(), red.clone())]
}

/// The saved report of the suite's own judge for a run it turns down: not credited, with
/// [`TURNED_DOWN`] as its reason.
fn turned_down() -> String {
    format!(
        r#"{{"cfg": "ordinary", "code": 1, "credited": false, "reason": "{TURNED_DOWN}", "targets": {{}}, "rows": []}}"#
    )
}

/// Where a laid run states the outcome of its failed test.
#[derive(Clone, Copy, PartialEq)]
enum Said {
    /// On the console alone: the evidence holds no outcome file.
    Console,
    /// In the outcome file of the test's program alone: the console's line of it is cut.
    Record,
    /// On the console alone, beside an outcome file in which the test passed.
    ConsoleAlone,
    /// Nowhere: the run holds no such test, and fails one of a target that the lane's script
    /// lists no test process for, the first declared one that requires a test.
    Elsewhere,
}

/// The header under which a build lists `target` and a run starts its executable.
fn header(target: &str) -> String {
    match target.strip_prefix("doc:") {
        Some(name) => format!("   Doc-tests {name}\n"),
        None => format!("     Running unittests src/lib.rs (target/debug/deps/{target}-0a)\n"),
    }
}

/// `listings` is the `list.txt` and the `ignored.txt` of a build of `declared` that the
/// selection judge takes for the committed inventory: each target lists its required tests,
/// a test of each required module that holds none of them and its declared ignores, and
/// lists those ignores as ignored.
fn listings(declared: &[Declared<'_>]) -> (String, String) {
    let (mut list, mut ignored) = (String::new(), String::new());
    for (target, [tests, modules, ignores]) in declared {
        let bare = |module: &&&str| {
            let under = format!("{module}::");
            !tests.iter().any(|test| test.starts_with(&under))
        };
        let witnesses = modules.iter().filter(bare);
        let witnesses = witnesses.map(|module| format!("{module}::witness_of_{target}"));
        let names = tests.iter().chain(ignores).map(|name| (*name).to_owned());
        let mut names: Vec<String> = names.chain(witnesses).collect();
        names.sort();
        names.dedup();
        let ignores: Vec<String> = ignores.iter().map(|name| (*name).to_owned()).collect();
        for (text, names) in [(&mut list, &names), (&mut ignored, &ignores)] {
            let listed: String = names.iter().map(|name| format!("{name}: test\n")).collect();
            let count = names.len();
            *text += &format!(
                "{}{listed}\n{count} tests, 0 benchmarks\n\n",
                header(target)
            );
        }
    }
    (list, ignored)
}

/// `laid` lays in `evidence` what a run of the workspace lane leaves where its suite's own
/// judge turns the run down, and returns `credit`'s judgment of it by the read-only path, over
/// the receipt that the lane's receipt step saves there. The lane stops at that judgment,
/// ahead of its `contract` step and of its lab step, so the evidence holds each file that a
/// completed receipt of the lane binds but `contract.txt` and `lab-test.txt`: the record of
/// the judged commit, which the lane writes
/// ahead of its first build, the pins, the two listings, as [`listings`] lays them, the passing run of each case that
/// mounts outside the hold, as the lane's script lists them, the suite's output, in which the
/// test `ok` passes and the test `red`, where the case gives one, fails, each under the test
/// process that holds it, its exit, a row of peak memory for each such process, with the
/// exit status 101 for the process of the failed test, the text `report` as the report that
/// the suite's judge saved, and the line of
/// the lane's failure. The saved report beside that line leaves the receipt completed. The
/// run starts the script's test processes alone, so the receipt step's second judgment of
/// the selection reads the run, refuses it as well and counts no execution. `said` says
/// where the run states the outcome of `red`; with an outcome file, each started executable
/// leaves one. `record` gives the record of peak memory that the run leaves from the one a
/// lane writes for it.
fn laid(
    checkout: &Checkout<'_>,
    evidence: &Path,
    (ok, red): (&str, Option<&str>),
    report: &str,
    record: &dyn Fn(String) -> String,
    said: Said,
) -> Judged {
    let script = fs::read_to_string(checkout.top.join(LANE_SCRIPT)).expect("the lane's script");
    let mounted = listed_cases(&script, MOUNT_CASE).expect("the script lists the cases that mount");
    let unheld: String = mounted
        .iter()
        .map(|case| format!("test {case} ... ok\n"))
        .collect();
    let declared = declared(checkout);
    let (list, ignored) = listings(&declared);
    let holds = |test: &str| holder(&declared, test).expect("one target holds the test");
    let mut started = processes(&script);
    let unlisted = |(target, [tests, ..]): &&Declared<'_>| {
        !started.contains(target) && !target.starts_with("doc:") && !tests.is_empty()
    };
    let (passing, failing) = match (said, red) {
        (Said::Elsewhere, _) => {
            let (target, [tests, ..]) = declared.iter().find(unlisted).expect("such a target");
            (holds(ok), Some((*target, tests[0])))
        }
        (_, red) => (holds(ok), red.map(|red| (holds(red), red))),
    };
    let red = failing.map(|(_, test)| test);
    let failing = failing.map(|(target, _)| target);
    if let Some(failing) = failing.filter(|failing| !started.contains(failing)) {
        started.push(failing);
    }
    let (mut run, mut peak) = (String::new(), String::new());
    for name in started {
        let (passes, fails) = (name == passing, Some(name) == failing);
        let cut = fails && said == Said::Record;
        let shown = match cut {
            true => "a line of another writer",
            false => "FAILED",
        };
        let held = [(passes, Some(ok), "ok"), (fails, red, shown)];
        let held = held.into_iter().filter(|(here, ..)| *here);
        let held: Vec<_> = held
            .filter_map(|(_, test, outcome)| Some((test?, outcome)))
            .collect();
        let ran: String = held
            .iter()
            .map(|(test, outcome)| format!("test {test} ... {outcome}\n"))
            .collect();
        let count = match held.len() {
            1 => "1 test".to_owned(),
            count => format!("{count} tests"),
        };
        let (word, end) = match fails {
            true => ("FAILED", "exit 101"),
            false => ("ok", "exit 0"),
        };
        let (passed, failed) = (u8::from(passes), u8::from(fails));
        run += &format!(
            "{}\nrunning {count}\n{ran}\ntest result: {word}. {passed} passed; {failed} failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n\n",
            header(name)
        );
        peak += &format!("{name}-0a\t{end}\t2048\t1024\n");
        if said != Said::Console {
            let outcome = |outcome: &str| match (outcome, said) {
                ("ok", _) | (_, Said::ConsoleAlone) => "ok",
                _ => "failed",
            };
            let outcomes: String = held
                .iter()
                .map(|(test, shown)| format!("{} {test}\n", outcome(shown)))
                .collect();
            let file = evidence.join(format!("{name}-0a.7.outcomes"));
            fs::write(file, outcomes).expect("the program's outcome file is written");
        }
    }
    let peak = record(peak);
    let commit = format!("{JUDGED}\n");
    for (name, text) in [
        ("commit.txt", commit.as_str()),
        ("pins.txt", "- rustc 1.99.0\n"),
        ("list.txt", list.as_str()),
        ("ignored.txt", ignored.as_str()),
        ("unheld.txt", unheld.as_str()),
        ("run.txt", run.as_str()),
        ("exit.txt", "101\n"),
        ("peak-rss.txt", peak.as_str()),
        ("report.json", report),
        (
            "failure.txt",
            "rust-lane.sh failed at its suite's judgment\n",
        ),
    ] {
        fs::write(evidence.join(name), text).expect("the run's file is written");
    }
    let environ = Environ::new();
    let (job, revision) = (Text::from(WORKSPACE), Text::from(JUDGED));
    let step = ("receipt", &job, None, evidence, None, false);
    let saved = judged(checkout, step, Vec::new(), &revision, &environ);
    saved.expect("the lane's receipt step saves the run's receipt");
    let saved = named(evidence, "receipt.json");
    let read = (
        "credit",
        &job,
        None,
        evidence,
        Some(saved.as_os_str()),
        true,
    );
    let lane = judged(checkout, read, Vec::new(), &revision, &environ);
    lane.expect("credit judges the stored run")
}

/// `failing_process` is the target under which the run that [`laid`] lays reports the test
/// `red`.
fn failing_process(checkout: &Checkout<'_>, red: &str) -> String {
    let failing = holder(&declared(checkout), red).expect("one target holds the test");
    failing.to_owned()
}

/// `failed_process` is `credit`'s reason for the row of the record of peak memory that names
/// the test process of `red` in the run that [`laid`] lays: the process of a test executable
/// whose test failed did not exit 0.
fn failed_process(checkout: &Checkout<'_>, red: &str) -> String {
    let failing = failing_process(checkout, red);
    format!(
        "{PROCESS_GAP}: peak-rss.txt holds a row of {failing}-0a (exit 101), which did not exit 0"
    )
}

/// `stopped` is the run that [`laid`] lays with the report that the suite's own judge saves
/// for a run it turns down, which is not credited and gives [`TURNED_DOWN`] as its reason.
///
/// `stopped` holds the refusals that `credit` returns ahead of the first under a record to
/// the order and the words that a row's judgment of such a run rests on: the absent
/// `contract.txt` and then the absent `lab-test.txt` are refused first, each as an evidence
/// file the receipt binds no digest for, the suite's own refusals stand behind them, and the
/// contract case's missing line, the exit of the failed test's process, where the lane's
/// script lists that process, and then the lab log that cannot be read for the run of the
/// script's lab cases are the last.
fn stopped(checkout: &Checkout<'_>, evidence: &Path, ok: &str, red: &str, stated: Said) -> Judged {
    let whole = |record: String| record;
    let tests = (ok, Some(red));
    let lane = laid(checkout, evidence, tests, &turned_down(), &whole, stated);
    let script = fs::read_to_string(checkout.top.join(LANE_SCRIPT)).expect("the lane's script");
    let unrecorded = lane.refusals.iter();
    let unrecorded = unrecorded.take_while(|refused| refused.record == Value::Null);
    let unrecorded: Vec<_> = unrecorded.collect();
    let codes: Vec<&str> = unrecorded.iter().map(|refused| refused.code).collect();
    let listed = stated != Said::Elsewhere;
    let mut order = vec![
        "unbound-input",
        "unbound-input",
        "selection-refused",
        "raw-failed",
        "zero-executions",
        "missing-result",
        "missing-result",
    ];
    order.extend(listed.then_some("missing-result"));
    assert_eq!(codes, order);
    let case = script
        .lines()
        .find_map(|line| line.strip_prefix("CONTRACT_CASE="));
    let case = case.expect("the script names its contract case");
    let lab = listed_cases(&script, LAB_CASES).expect("the script lists its lab cases");
    let absent = [0, 1].into_iter().chain(5..order.len());
    let absent: Vec<String> = absent
        .map(|at| said(&unrecorded[at].reason).to_string())
        .collect();
    let mut words = vec![
        "the receipt binds no digest for contract.txt".to_owned(),
        "the receipt binds no digest for lab-test.txt".to_owned(),
        format!(
            "the protocol contract case {case} has no passing line in the contract.txt the receipt binds"
        ),
    ];
    words.extend(listed.then(|| failed_process(checkout, red)));
    words.push(format!(
        "lab-test.txt cannot be read for the run of {} in the lab step: the evidence holds no bytes of a digest the receipt names for it",
        lab.join(" and of ")
    ));
    assert_eq!(absent, words);
    lane
}

/// `ended` is the exit status of the judgment of a row over `record` on the run `lane`, and
/// the line that the command prints for it behind the tool's name, as the command's own
/// report writes both: the outcome's word, the detail and, where the run says a reason beside
/// its detail, that reason.
fn ended(checkout: &Checkout<'_>, lane: &Judged, record: &str) -> (u8, String) {
    let environ = Environ::new();
    let judge = Judge {
        ledger: "verification/e/ledger.json",
        project: None,
        row: "r",
        job: WORKSPACE,
        module: None,
        selection: Selection::Record(record),
    };
    let run = Run {
        top: checkout.top,
        environ: &environ,
        checkout,
        commit: JUDGED,
        side: Tree::new(checkout.top, &environ).at(JUDGED),
        judge: &judge,
        mutant: Mutant {
            path: "",
            old: "",
            new: "",
            expect: "",
        },
        reported: None,
    };
    let ended = verdict(&run, &Workspace, lane, &[], false);
    let ended = ended.unwrap_or_else(|fault| panic!("{}", fault.reason()));
    let printed = report(judge.row, "live", "stored", &ended, None);
    let line = printed.stderr.strip_prefix("verify-receipts: ");
    let line = line.and_then(|line| line.strip_suffix('\n'));
    let line = line.unwrap_or_else(|| panic!("the report prints no line: {:?}", printed.stderr));
    (printed.code, line.to_owned())
}

/// A run of the lane that its suite's own judge turned down is refused in the suite's words.
/// `credit` refuses the `contract.txt` and the `lab-test.txt` that such a run never wrote
/// twice each under no record: as an evidence file whose digest the receipt does not bind,
/// ahead of the suite's own refusal, and, ahead of the records' refusals, as the contract
/// case's missing line and as the lab log that cannot be read. A row whose own
/// test passed in the run ends as a tool failure, exit 2, whose line gives the reason of the
/// suite's saved report. A judgment that takes a refusal of an absent file for the run's own
/// names that file, and its line says nothing of what the suite refused.
/// The case holds two runs: one whose failed test a listed test process holds, which
/// `credit` also refuses by that process's exit, and one whose failed test another target
/// holds, with the four refusals alone. A judgment that passes the four over only beside
/// the fifth names an absent file on the second.
#[test]
fn a_row_whose_test_passed_in_a_run_its_suite_turned_down_is_refused_by_the_suite_s_reason() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let [(row, ok), (_, red)] = singles(&checkout);
    let scratch = Directory::new("row-stopped-suite-passed");
    let lane = stopped(&checkout, &scratch.0, &ok, &red, Said::Console);
    let none = "no refusal names the row's selection, and a run with a refusal credits none";
    let line = format!("tool-failure: {row}: workspace selection-refused: {TURNED_DOWN}; {none}");
    assert_eq!(ended(&checkout, &lane, &row), (2, line.clone()));
    let scratch = Directory::new("row-stopped-elsewhere-passed");
    let lane = stopped(&checkout, &scratch.0, &ok, &red, Said::Elsewhere);
    assert_eq!(ended(&checkout, &lane, &row), (2, line));
}

/// A row whose own test failed in a run that its suite's judge turned down is a mismatch by
/// that test, exit 1: the refusals of the `contract.txt` and of the `lab-test.txt` that the
/// stopped run never wrote decide no row. A judgment that lets one of them decide ends the
/// row as a tool failure, exit 2, with a line that names its file and no test, so a run in
/// which the row's own check failed gives no mismatch.
/// Neither does the refusal of the process that the failed test ended with a status other
/// than 0 decide a row: the case holds the run with that fifth refusal, and the run whose
/// failed test another target holds, with the four alone.
#[test]
fn a_row_whose_test_failed_in_a_run_its_suite_turned_down_is_a_mismatch_by_that_test() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let [(_, ok), (row, red)] = singles(&checkout);
    let scratch = Directory::new("row-stopped-suite-failed");
    let lane = stopped(&checkout, &scratch.0, &ok, &red, Said::Console);
    let line = format!("mismatch: {row}: workspace missing-result: {red} has no ok outcome");
    assert_eq!(ended(&checkout, &lane, &row), (1, line.clone()));
    let scratch = Directory::new("row-stopped-elsewhere-failed");
    let lane = stopped(&checkout, &scratch.0, &ok, &red, Said::Elsewhere);
    assert_eq!(ended(&checkout, &lane, &row), (1, line));
}

/// `below` is the object that `receipt` holds under the names of `path`, one below the other,
/// for a change of one of its members.
fn below<'a>(receipt: &'a mut Value, path: &[&str]) -> &'a mut Object {
    let mut at = receipt;
    for name in path {
        let Value::Object(members) = at else {
            panic!("{name} stands below no object of the receipt");
        };
        let member = members.get_mut(name);
        at = member.unwrap_or_else(|| panic!("the receipt holds no {name}"));
    }
    match at {
        Value::Object(members) => members,
        _ => panic!("{path:?} names no object of the receipt"),
    }
}

/// `each_stands` holds that each of the four refusals of the two unwritten files decides a
/// row over `record` on the run `lane`: the stopped run, under a receipt that the caller
/// changed in one member. The four are the refusals under no record that carry `credit`'s
/// words for a `contract.txt` or a `lab-test.txt` that the receipt binds no digest of, for
/// the contract case's missing line and for the lab log that cannot be read, taken by the
/// names of those words, at the places to which [`stopped`] holds them. The row ends as a
/// tool failure, exit 2, whose line gives the refusal's code and reason: by the first of the
/// four on the run as it stands, and by each of the four on the run with the other three taken
/// out. A judgment that passes one of them over gives the suite's saved reason in its place.
/// The refusal of the failed test's process, by `credit`'s words for the record of the test
/// processes, is held as a fifth beside the four, in the same way.
fn each_stands(checkout: &Checkout<'_>, lane: &Judged, record: &str) {
    let absent = |refused: &Refused| {
        let reason = said(&refused.reason).to_string();
        let unbound = reason.strip_prefix(UNBOUND_DIGEST);
        let unread = reason.strip_prefix(LAB_LOG);
        refused.record == Value::Null
            && (unbound == Some(CONTRACT)
                || unbound == Some(LAB_LOG)
                || reason.ends_with(NO_CONTRACT_LINE)
                || reason.starts_with(PROCESS_GAP)
                || unread.is_some_and(|run| run.starts_with(UNREAD_RUN)))
    };
    let places = 0..lane.refusals.len();
    let five: Vec<usize> = places
        .clone()
        .filter(|&at| absent(&lane.refusals[at]))
        .collect();
    assert_eq!(five, [0, 1, 5, 6, 7], "{:?}", lane.refusals);
    let line = |at: usize| {
        let (code, reason) = (lane.refusals[at].code, said(&lane.refusals[at].reason));
        format!("tool-failure: {record}: workspace {code}: {reason}")
    };
    assert_eq!(ended(checkout, lane, record), (2, line(five[0])));
    for &kept in &five {
        let left = places
            .clone()
            .filter(|at| *at == kept || !five.contains(at));
        let alone = Judged {
            records: lane.records.clone(),
            refusals: left.map(|at| lane.refusals[at].clone()).collect(),
            receipt: lane.receipt.clone(),
            imported_sha256: None,
            passed: lane.passed.clone(),
            failed: lane.failed.clone(),
            evidence: lane.evidence.clone(),
        };
        assert_eq!(ended(checkout, &alone, record), (2, line(kept)));
    }
}

/// The four refusals of the two unwritten files stand in a row's judgment under a receipt
/// whose saved report reads credited: a lane whose suite's judge credited the run goes on to
/// its `contract` step and to its lab step, so no stop ahead of both left the files unwritten.
/// The case lays the stopped run and sets `credited` of the receipt's saved report to true.
/// A build that passes the four over without reading that member, for every completed
/// receipt that binds neither file, ends the row by the suite's saved reason here.
#[test]
fn the_refusals_of_the_two_unwritten_files_stand_under_a_receipt_whose_saved_report_reads_credited()
{
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let [(row, ok), (_, red)] = singles(&checkout);
    let scratch = Directory::new("row-stopped-report-credited");
    let mut lane = stopped(&checkout, &scratch.0, &ok, &red, Said::Console);
    below(&mut lane.receipt, &["selection", "report"]).insert("credited", Value::Bool(true));
    each_stands(&checkout, &lane, &row);
}

/// The four refusals stand in a row's judgment under a receipt that binds a digest of
/// `contract.txt` and none of `lab-test.txt`: such a receipt shows a lane that reached its
/// `contract` step, which is another state than a stop ahead of both steps. The case lays the
/// stopped run and binds `contract.txt` in the receipt's `inputs`, under the digest that the
/// receipt binds for the commit's record. `credit` refuses no unbound digest of a file that a
/// stored receipt binds, so the case holds the arm's rule on its two inputs, the refusal and
/// the receipt, and not a run that `credit` would give. A build that reads the binding of
/// `lab-test.txt` alone takes this receipt for the stopped lane's and passes the four over.
#[test]
fn the_refusals_of_the_two_unwritten_files_stand_under_a_receipt_that_binds_the_contract_file_alone()
 {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let [(row, ok), (_, red)] = singles(&checkout);
    let scratch = Directory::new("row-stopped-contract-bound");
    let mut lane = stopped(&checkout, &scratch.0, &ok, &red, Said::Console);
    let inputs = below(&mut lane.receipt, &["inputs"]);
    let digest = inputs
        .get("commit.txt")
        .expect("the receipt binds the commit's record");
    let digest = digest.clone();
    inputs.insert(CONTRACT, digest);
    each_stands(&checkout, &lane, &row);
}

/// The four refusals stand in a row's judgment under a receipt that binds a digest of
/// `lab-test.txt` and none of `contract.txt`: a receipt that binds the lab step's log shows a
/// lane that reached that step, which is another state than a stop ahead of both steps. The
/// case lays the stopped run and binds `lab-test.txt` in the receipt's `inputs`, under the
/// digest that the receipt binds for the commit's record. `credit` refuses no unbound digest
/// of a file that a stored receipt binds, so the case holds the arm's rule on its two inputs,
/// the refusal and the receipt, and not a run that `credit` would give. A build that reads
/// the binding of `contract.txt` alone takes this receipt for the stopped lane's and passes
/// the four over.
#[test]
fn the_refusals_of_the_two_unwritten_files_stand_under_a_receipt_that_binds_the_lab_log_alone() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let [(row, ok), (_, red)] = singles(&checkout);
    let scratch = Directory::new("row-stopped-lab-log-bound");
    let mut lane = stopped(&checkout, &scratch.0, &ok, &red, Said::Console);
    let inputs = below(&mut lane.receipt, &["inputs"]);
    let digest = inputs
        .get("commit.txt")
        .expect("the receipt binds the commit's record");
    let digest = digest.clone();
    inputs.insert(LAB_LOG, digest);
    each_stands(&checkout, &lane, &row);
}

/// A saved report that states no verdict is no refusal of the suite's, and a row over such a
/// run passes no refusal over. The run holds the suite's evidence with one test, which
/// passed, and beside it a report with no `credited`, or with one that is no truth value, so
/// nothing says that the lane stopped at its suite's judgment. A row over a record whose test
/// the run did not hold ends as a tool failure, exit 2, by the first refusal of the run:
/// of the unwritten `contract.txt` where the run left neither file of its later steps, and
/// of the saved report that is not credited where the run holds both and its receipt binds
/// them. A judgment that reads the member that the receipt's derivation filled as the
/// report's own word passes the refusals of the unwritten files over in the first run, and
/// one that passes the suite's refusal over whatever the report states does so in the
/// second; each ends the row as a mismatch by its test, on a run that no judge of the suite
/// turned down.
#[test]
fn a_row_over_a_run_whose_saved_report_states_no_verdict_is_a_tool_failure() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let [(_, ok), (row, _)] = singles(&checkout);
    let whole = |record: String| record;
    let script = fs::read_to_string(checkout.top.join(LANE_SCRIPT)).expect("the lane's script");
    let case = script
        .lines()
        .find_map(|line| line.strip_prefix("CONTRACT_CASE="));
    let contract = format!(
        "test {} ... ok\n",
        case.expect("the script's contract case")
    );
    let lab = listed_cases(&script, LAB_CASES).expect("the script lists its lab cases");
    let lab: String = lab
        .iter()
        .map(|case| format!("test {case} ... ok\n"))
        .collect();
    let unbound = "unbound-input: the receipt binds no digest for contract.txt";
    let refused = "selection-refused: the saved report.json is not credited";
    for report in [
        "{}",
        r#"{"credited": null}"#,
        r#"{"credited": 0}"#,
        r#"{"credited": ""}"#,
    ] {
        for (late, first) in [(false, unbound), (true, refused)] {
            let scratch = Directory::new("row-report-states-no-verdict");
            if late {
                for (name, text) in [(CONTRACT, &contract), (LAB_LOG, &lab)] {
                    fs::write(scratch.0.join(name), text).expect("a later step's file");
                }
            }
            let tests = (ok.as_str(), None);
            let lane = laid(&checkout, &scratch.0, tests, report, &whole, Said::Console);
            let line = format!("tool-failure: {row}: workspace {first}");
            assert_eq!(ended(&checkout, &lane, &row), (2, line), "{report} {late}");
        }
    }
}

/// One refusal more is passed over and no other. Beside the row of the failed test's process,
/// the record of peak memory holds a row of a second executable of that process's name, which
/// no line of the suite's output names. That row is no outcome of the suite, so the record
/// does not agree with the run: each row of the run, the one whose test failed and the one
/// whose test passed, ends as a tool failure, exit 2, by `credit`'s refusal of the record,
/// which names the first row that did not exit 0. A judgment that looked at the failed test's
/// process alone and passed that refusal over would give each row its own verdict on a run
/// whose record of the test processes does not stand.
#[test]
fn a_record_of_the_test_processes_with_another_gap_stays_a_tool_failure_beside_a_failed_test() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let [(passed, ok), (failed, red)] = singles(&checkout);
    let failing = failing_process(&checkout, &red);
    let second = |record: String| format!("{record}{failing}-0b\texit 0\t2048\t1024\n");
    let scratch = Directory::new("row-stopped-second-row");
    let tests = (ok.as_str(), Some(red.as_str()));
    let lane = laid(
        &checkout,
        &scratch.0,
        tests,
        &turned_down(),
        &second,
        Said::Console,
    );
    let gap = failed_process(&checkout, &red);
    for row in [passed, failed] {
        let line = format!("tool-failure: {row}: workspace missing-result: {gap}");
        assert_eq!(ended(&checkout, &lane, &row), (2, line));
    }
}

/// The exit of a test process is the suite's own outcome only where a test of that process
/// failed and an exit status ended it. In the first run the process of the passed test ends
/// with the status 3 beside the failed test's process, and in the second a signal ends the
/// failed test's process, whose row then holds no peak of its own. Each row of each run ends
/// as a tool failure, exit 2, by `credit`'s refusal of the record: in the first run it names
/// the first row that did not exit 0, in the order of the script's test processes, and in
/// the second the row with no peak of its own. A judgment that passed over each row that did
/// not exit 0 would give the first run's rows their own verdicts.
#[test]
fn a_test_process_that_no_failed_test_ended_stays_a_tool_failure_beside_a_failed_test() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let [(passed, ok), (failed, red)] = singles(&checkout);
    let script = fs::read_to_string(checkout.top.join(LANE_SCRIPT)).expect("the lane's script");
    let passing = failing_process(&checkout, &ok);
    let failing = failing_process(&checkout, &red);
    let changed = |record: String, from: &str, to: &str| {
        assert_eq!(record.matches(from).count(), 1, "{record}");
        record.replace(from, to)
    };
    let exited = |record: String| {
        let row = format!("{passing}-0a\texit 0\t");
        changed(record, &row, &format!("{passing}-0a\texit 3\t"))
    };
    let signalled = |record: String| {
        let row = format!("{failing}-0a\texit 101\t2048\t1024\n");
        changed(record, &row, &format!("{failing}-0a\tsignal 6\t2048\n"))
    };
    let names = processes(&script);
    let first = names
        .iter()
        .find(|name| **name == passing || **name == failing);
    let first = match first {
        Some(first) if *first == passing => format!("{passing}-0a (exit 3)"),
        _ => format!("{failing}-0a (exit 101)"),
    };
    let runs: [(&dyn Fn(String) -> String, String); 2] = [
        (
            &exited,
            format!("peak-rss.txt holds a row of {first}, which did not exit 0"),
        ),
        (
            &signalled,
            format!(
                "the library's test process {failing}-0a (signal 6) has no own peak in its row"
            ),
        ),
    ];
    for (record, gap) in runs {
        let scratch = Directory::new("row-stopped-other-process");
        let tests = (ok.as_str(), Some(red.as_str()));
        let lane = laid(
            &checkout,
            &scratch.0,
            tests,
            &turned_down(),
            record,
            Said::Console,
        );
        for row in [&passed, &failed] {
            let line =
                format!("tool-failure: {row}: workspace missing-result: {PROCESS_GAP}: {gap}");
            let (exit, ended) = ended(&checkout, &lane, row);
            assert!(exit == 2 && ended.starts_with(&line), "{ended}");
        }
    }
}

/// The failed tests are the ones that the receipt's derivation read, and where the run left
/// an outcome file for each program those are the files' names and not the console's. In the
/// first run another writer cuts the console's line of the failed test, so the console names
/// no failed test and the program's outcome file alone does: the row over that test is a
/// mismatch by it, exit 1, and the row whose test passed is refused by the suite's reason. In
/// the second run the console shows a failed line of the test and the program's outcome file
/// holds it as passed: no failed test of that program is recorded, so its exit is no outcome
/// of the suite and each row ends as a tool failure, exit 2, by `credit`'s refusal of the
/// record. A judgment that read the console again would end the first run's rows as tool
/// failures and give the second run's rows their own verdicts.
#[test]
fn the_failed_tests_of_a_row_s_run_are_the_outcome_files_where_the_run_left_them() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let checkout = Checkout::read(&top).expect("the checkout's committed files are read");
    let [(passed, ok), (failed, red)] = singles(&checkout);
    let whole = |record: String| record;
    let tests = (ok.as_str(), Some(red.as_str()));
    let scratch = Directory::new("row-stopped-outcome-file");
    let lane = laid(
        &checkout,
        &scratch.0,
        tests,
        &turned_down(),
        &whole,
        Said::Record,
    );
    let failing = failing_process(&checkout, &red);
    assert_eq!(lane.failed, [Text::from(failing.as_str())]);
    let line = format!("mismatch: {failed}: workspace missing-result: {red} has no ok outcome");
    assert_eq!(ended(&checkout, &lane, &failed), (1, line));
    let none = "no refusal names the row's selection, and a run with a refusal credits none";
    let line =
        format!("tool-failure: {passed}: workspace selection-refused: {TURNED_DOWN}; {none}");
    assert_eq!(ended(&checkout, &lane, &passed), (2, line));
    let scratch = Directory::new("row-stopped-console-alone");
    let lane = laid(
        &checkout,
        &scratch.0,
        tests,
        &turned_down(),
        &whole,
        Said::ConsoleAlone,
    );
    assert_eq!(lane.failed, Vec::<Text>::new());
    let gap = failed_process(&checkout, &red);
    for row in [passed, failed] {
        let line = format!("tool-failure: {row}: workspace missing-result: {gap}");
        assert_eq!(ended(&checkout, &lane, &row), (2, line));
    }
}
