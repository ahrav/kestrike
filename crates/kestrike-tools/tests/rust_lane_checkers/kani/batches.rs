//! The batch cases check the lane's judge calls, evidence, deadlines and stops.

use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::Value;
use kestrike_tools::python::{equal, hexdigest};
use regex::Regex;

use super::super::{
    checkout, count, exists, items, made, member, names, object, read_file,
    refuse_evidence_aliases, string, text, written,
};
use super::KANI;
use super::fixture::{BatchLane, HANG, ignoring, unheard};
use super::left::{
    EARLIER_LINE, Left, SUMMARY, Unwritable, assert_evidence_unlinked_by_the_standard_rm,
    assert_failed_provision_spared, assert_own_file, assert_own_summary_replaced,
    assert_stop_keeps_an_entry_it_cannot_unlink,
    assert_stop_sends_no_byte_to_a_fifo_it_cannot_unlink, assert_stopped_in_the_lock_digest,
    bound_by_the_mode, inert_rm, path_without_rm, stopped_in_the_lock_digest,
};
use crate::chaos_receipt_replay::defaulted;
use crate::fis_support::process::Running;
use crate::pre_push_checks::push::{Run, signal, which};
use crate::process_support::Stat;
use crate::restart::executable;
use crate::rust_lane::fixture::git;
use crate::rust_lane::tool::{SAID, unread};
use crate::rust_lane::{Lane, pid_record};
use crate::rust_lane_deadline::tracked;
use crate::rust_lane_text::{function, measured_comment, measured_run};

const RECORD: &str = "kani-run.json";

fn intercept_judge(fixture: &BatchLane) {
    let real = which("bash");
    executable(
        &fixture.lane.bin().join("bash"),
        &format!(
            concat!(
                "#!{}\n",
                "if [ \"${{1:-}} ${{2:-}}\" = \"scripts/tool.sh judge-kani\" ]; then\n",
                "  if [ -n \"${{STUB_REFUSE:-}}\" ] && [[ \" ${{*:3}} \" == *\" $STUB_REFUSE \"* ]]; then\n",
                "    echo \"judge-kani: planted refusal of $STUB_REFUSE\" >&2; exit 2\n  fi\n",
                "  if [ -n \"${{STUB_ANSWER:-}}\" ] && [[ \" ${{*:3}} \" == *\" $STUB_ANSWER \"* ]]; then\n",
                "    [ -z \"${{STUB_LINE:-}}\" ] || echo \"$STUB_LINE\"; exit 0\n  fi\nfi\n",
                "exec {} \"$@\"\n",
            ),
            real.display(),
            super::super::quoted(&real)
        ),
    );
}

#[test]
fn a_judge_command_that_refuses_fails_the_kani_lane_with_its_own_reason() {
    let fixture = BatchLane::new();
    intercept_judge(&fixture);
    let step = fixture.run("schedule", &[]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let failure = fixture.lane.read("evidence/failure.txt");
    assert!(
        failure.contains("profile 'schedule' is not declared"),
        "{failure}"
    );
    assert!(
        failure.contains("bash scripts/tool.sh judge-kani batches --profile schedule refused: "),
        "{failure}"
    );
    assert!(
        !exists(&fixture.evidence.join("provision.txt")),
        "the lane provisioned Kani for an undeclared profile"
    );
    let evidence = fixture.evidence.display();
    for (command, words) in [
        ("arguments", "arguments".to_owned()),
        (
            "remaining",
            format!("record remaining --evidence {evidence}"),
        ),
    ] {
        let step = fixture.run("pr", &[("STUB_REFUSE", command)]);
        assert_eq!(step.code, Some(1), "{step:?}");
        let failure = fixture.lane.read("evidence/failure.txt");
        assert!(
            failure.contains(&format!("judge-kani: planted refusal of {command}")),
            "{failure}"
        );
        assert!(
            failure.contains(&format!(
                "bash scripts/tool.sh judge-kani {words} refused: "
            )),
            "{failure}"
        );
        assert!(
            !exists(&fixture.evidence.join("kani-1.argv")),
            "the lane ran a batch after a refusal"
        );
    }
}

#[test]
fn an_answer_of_record_remaining_that_is_no_deadline_fails_the_kani_lane_before_a_batch_starts() {
    let fixture = BatchLane::new();
    intercept_judge(&fixture);
    for line in ["", "5", "soon 0.000", "5 soon"] {
        let step = fixture.run("pr", &[("STUB_ANSWER", "remaining"), ("STUB_LINE", line)]);
        assert_eq!(step.code, Some(1), "{step:?}");
        assert_eq!(
            fixture.lane.read("evidence/failure.txt"),
            format!("record remaining printed no deadline: {line}\n")
        );
        assert!(
            names(&fixture.evidence, "kani", ".argv").is_empty(),
            "the lane recorded a batch under no deadline"
        );
        assert!(
            !exists(&fixture.lane.path("kani-runs.txt")),
            "the lane ran a batch under no deadline"
        );
    }
}

#[test]
fn a_kani_listing_that_writes_no_file_fails_the_lane_and_leaves_an_earlier_listing_unread() {
    let fixture = BatchLane::new();
    written(
        &fixture.top.join("crates/kestrike/kani-list.json"),
        "{\"standard-harnesses\": {\"src/lib.rs\": [\"stale::harness\"]}}",
    );
    let step = fixture.run("pr", &[("STUB_NO_LISTING", "1")]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let failure = fixture.lane.read("evidence/failure.txt");
    assert!(
        failure.contains("cargo kani --lib list wrote no kani-list.json"),
        "{failure}"
    );
    assert!(
        !exists(&fixture.evidence.join("kani-list.json")),
        "the lane took an earlier run's listing"
    );
}

#[test]
fn the_kani_lane_keeps_each_build_s_dependency_record_and_the_receipt_binds_what_it_names() {
    let fixture = BatchLane::new();
    let step = fixture.run("pr", &[]);
    let report = fixture.report(&step);
    assert_eq!(
        (step.code, member(&report, "code")),
        (Some(0), &count(0)),
        "{step:?} {report:?}"
    );
    let total = fixture.pr.len();
    assert!(
        total > 1,
        "the premise: the pr profile runs several batches"
    );
    let top = fixture.top.display().to_string();
    let built = fs::canonicalize(fixture.lane.dir())
        .expect("the lane's directory resolves")
        .join("kani-target/kani/stub/debug");
    let record = format!(
        "{}/libkestrike.rlib: {top}/crates/kestrike/src/lib.rs \
         {top}/crates/spdk-sys/../kestrike-tools/src/measure/sha256.rs /usr/lib/outside.a\n",
        built.display()
    );
    let receipt = fixture.record("receipt.json");
    let inputs = member(&receipt, "inputs");
    let records: Vec<String> = std::iter::once("kani-list.d".to_owned())
        .chain((1..=total).map(|index| format!("kani-{index}.d")))
        .collect();
    for name in &records {
        assert_eq!(read_file(&fixture.evidence.join(name)), record, "{name}");
        assert_eq!(
            string(member(inputs, name)),
            hexdigest(record.as_bytes()),
            "{name}"
        );
    }
    let taken = "crates/kestrike-tools/src/measure/sha256.rs";
    let bytes = fs::read(fixture.top.join(taken)).expect("the top holds the file the build took");
    assert_eq!(string(member(inputs, taken)), hexdigest(&bytes));

    let step = fixture.run("pr", &[("STUB_REBUILT", &fixture.pr[1][0])]);
    let report = fixture.report(&step);
    assert_eq!(
        (step.code, member(&report, "code")),
        (Some(1), &count(2)),
        "{step:?}"
    );
    assert_eq!(
        string(member(&report, "reason")),
        format!(
            "kani-2.d and kani-list.d name different inputs: \
             '{top}/crates/kestrike/src/lib.rs.orig' stands in one of them alone, so the batch's \
             build read other files than the listing's build (batch 2 of {total})"
        )
    );

    let step = fixture.run("pr", &[("STUB_UNBUILT", &fixture.pr[1][0])]);
    let report = fixture.report(&step);
    assert_eq!(
        (step.code, member(&report, "code")),
        (Some(1), &count(2)),
        "{step:?}"
    );
    assert_eq!(
        string(member(&report, "reason")),
        format!(
            "the evidence holds no kani-2.d, Cargo's record of the inputs to the batch's build \
             (batch 2 of {total})"
        ),
        "the target directory still held the record of the batch before"
    );
}

#[test]
fn a_kani_listing_that_leaves_no_dependency_record_fails_the_lane_ahead_of_its_first_batch() {
    let fixture = BatchLane::new();
    for warm in [false, true] {
        let step = fixture.run("pr", &[("STUB_NO_RECORD", "1")]);
        assert_eq!(step.code, Some(1), "{warm} {step:?}");
        assert_eq!(
            fixture.lane.read("evidence/failure.txt"),
            "cargo kani --lib list left no one dependency record of the library in its target \
             directory\n",
            "{warm}"
        );
        assert!(
            names(&fixture.evidence, "kani", ".argv").is_empty(),
            "the lane ran a batch with no record of the listing's build: {warm}"
        );
        assert!(!exists(&fixture.evidence.join("kani-list.d")), "{warm}");
        if !warm {
            let step = fixture.run("pr", &[]);
            assert_eq!(step.code, Some(0), "{step:?}");
            let record = "kani-target/kani/stub/debug/libkestrike.d";
            assert!(
                exists(&fixture.lane.path(record)),
                "the premise: a run leaves its last build's record in the target directory"
            );
        }
    }
}

#[test]
fn a_name_cargo_s_record_cannot_state_fails_the_kani_lane_ahead_of_the_listing() {
    let fixture = BatchLane::new();
    let tracked = "crates/kestrike-tools/src/measure/sha256.rs";
    assert!(exists(&fixture.top.join(tracked)), "the premise");
    let named = PathBuf::from(format!("{tracked}\t"));
    written(&fixture.top.join(&named), "an untracked file\n");
    let step = fixture.run("pr", &[]);
    assert_eq!(step.code, Some(1), "{step:?}");
    assert_eq!(
        fixture.lane.read("evidence/failure.txt"),
        format!(
            "the checkout holds the name '{tracked}\\t', which Cargo's dependency record cannot \
             state: it holds white space other than a space, ends in a space, or has a step that \
             ends in a backslash\n"
        )
    );
    assert!(
        ["list.txt", "kani-list.json", "kani-list.d"]
            .iter()
            .all(|left| !exists(&fixture.evidence.join(left)))
            && fixture.ran().is_empty(),
        "the lane listed or ran a batch beside the name"
    );
}

#[test]
fn a_name_below_the_checkout_s_target_or_git_directory_passes_the_kani_lane_s_name_check() {
    let fixture = BatchLane::new();
    for place in ["target/tmp/case", ".git"] {
        let place = fixture.top.join(place);
        made(&place);
        written(&place.join("top\n"), "a file of another run\n");
    }
    let step = fixture.run("pr", &[]);
    assert_eq!(step.code, Some(0), "{step:?}");
}

/// The Git index retains the tab-suffixed name after the test removes the file from the work
/// tree.
#[test]
fn a_tracked_name_cargo_s_record_cannot_state_fails_the_judgment_of_a_kani_run() {
    let fixture = BatchLane::new();
    let named = fixture.top.join("scripts/tool.sh\t");
    written(&named, "a tracked file\n");
    git(&fixture.lane, &fixture.top, &["add", "--force", "--all"]);
    let commit = ["commit", "--quiet", "-m", "a tracked name"];
    git(&fixture.lane, &fixture.top, &commit);
    fs::remove_file(&named).expect("the file leaves the work tree");
    let step = fixture.run("pr", &[]);
    let report = fixture.report(&step);
    assert_eq!(
        (step.code, member(&report, "code")),
        (Some(1), &count(2)),
        "{step:?}"
    );
    assert_eq!(
        string(member(&report, "reason")),
        "Git tracks 'scripts/tool.sh\\t', a name that Cargo's dependency record cannot state: \
         it holds white space other than a space, ends in a space, or has a step that ends in a \
         backslash"
    );
}

fn earlier(fixture: &BatchLane) -> [PathBuf; 2] {
    let deps = fixture.lane.path("kani-target/kani/stub/debug/deps");
    made(&deps);
    ["libkestrike-earlier.rlib", "libkept_threads-earlier.rlib"].map(|name| {
        let library = deps.join(name);
        written(&library, "the library of another source\n");
        library
    })
}

#[test]
fn a_kani_run_removes_an_earlier_build_from_its_target_directory_ahead_of_the_listing() {
    let fixture = BatchLane::new();
    let libraries = earlier(&fixture);
    let step = fixture.run("pr", &[]);
    assert_eq!(
        step.code,
        Some(0),
        "the stand-in's listing exits 101 beside a library of an earlier build: {step:?}"
    );
    for library in &libraries {
        assert!(
            !exists(library),
            "the run left {library:?} of an earlier run, which Cargo takes as fresh by the times \
             of the checkout's files"
        );
    }
}

#[test]
fn a_comparison_removes_an_earlier_build_from_its_target_directory_ahead_of_its_first_arm() {
    let fixture = BatchLane::new();
    let libraries = earlier(&fixture);
    let step = fixture.compared(&fixture.pr[0][0], &[]);
    assert_eq!(step.code, Some(1), "{step:?}");
    for arm in ["without", "with"] {
        assert_eq!(
            read_file(&fixture.evidence.join(format!("compare-{arm}.exit"))),
            "0\n",
            "the stand-in's {arm} arm exits 101 beside a library of an earlier build"
        );
    }
    for library in &libraries {
        assert!(!exists(library), "{library:?}");
    }
}

#[test]
fn each_arm_of_a_comparison_builds_in_the_directory_the_lane_removed() {
    let fixture = BatchLane::new();
    let removed = fs::canonicalize(fixture.lane.dir())
        .expect("the lane's directory resolves")
        .join("kani-target/kani");
    let builds = fixture.lane.path("builds.txt");
    let logged = [
        ("STUB_BUILDS", builds.to_str().expect("the path is UTF-8")),
        ("CARGO_BUILD_BUILD_DIR", "/elsewhere"),
    ];
    let step = fixture.compared(&fixture.pr[0][0], &logged);
    assert_eq!(step.code, Some(1), "{step:?}");
    assert_eq!(
        read_file(&builds),
        format!("{0}\n{0}\n", removed.display()),
        "CARGO_BUILD_BUILD_DIR of each arm's Cargo"
    );
}

#[test]
fn a_kani_lane_holds_its_target_directory_s_lock_and_refuses_a_directory_another_holds() {
    let fixture = BatchLane::new();
    let harness = fixture.pr[0][0].clone();
    let target = fs::canonicalize(fixture.lane.dir())
        .expect("the lane's directory resolves")
        .join("kani-target");
    let libraries = earlier(&fixture);
    let held = fs::File::open(&target).expect("the target directory opens");
    // SAFETY: `flock` takes the descriptor of `held`, which stays open until the drop below.
    let taken = unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(taken, 0, "the premise: the case holds the lock");
    let records = [
        "report.json",
        "commit.txt",
        "kani-1.txt",
        "compare-with.txt",
    ]
    .map(|name| fixture.evidence.join(name));
    made(&fixture.evidence);
    for record in &records {
        written(record, "of the lane that holds the lock\n");
    }
    for compare in [false, true] {
        let step = if compare {
            fixture.compared(&harness, &[])
        } else {
            fixture.run("pr", &[])
        };
        assert_eq!(step.code, Some(2), "{compare} {step:?}");
        assert_eq!(
            step.stderr,
            format!(
                "{}: the lock of the Kani target directory {} is held: another Kani lane, \
                 or a process that one left, builds there; wait for it to end, or set \
                 RUNNER_TEMP or TMPDIR to another directory\n",
                if compare { "kani-compare" } else { "kani" },
                target.display()
            )
        );
        for record in &records {
            assert_eq!(
                read_file(record),
                "of the lane that holds the lock\n",
                "the refused lane wrote into evidence that the other lane may write: {compare}"
            );
        }
        assert!(!exists(&fixture.evidence.join("failure.txt")), "{compare}");
        assert!(
            libraries.iter().all(|library| exists(library)),
            "the lane removed a build from a directory whose lock it does not hold: {compare}"
        );
        assert!(
            !exists(&fixture.evidence.join("provision.txt")) && fixture.ran().is_empty(),
            "the lane went on without the lock: {compare}"
        );
    }
    // The unlock ends the lock for every holder of the open file. A child that a sibling case
    // starts holds every open file of this process until it executes, so behind the drop alone
    // the lock could stand on, and the lane's next run takes it.
    held.unlock()
        .expect("the premise: the case gives the lock back");
    drop(held);
    let locks = fixture.lane.path("locks.txt");
    let logged = [("STUB_LOCKS", locks.to_str().expect("the path is UTF-8"))];
    let step = fixture.run("pr", &logged);
    assert_eq!(step.code, Some(0), "{step:?}");
    let step = fixture.compared(&harness, &logged);
    assert_eq!(step.code, Some(1), "{step:?}");
    let states = read_file(&locks);
    let states: Vec<&str> = states.lines().collect();
    assert_eq!(
        states,
        vec!["held"; 1 + fixture.pr.len() + 2],
        "the listing, each batch and each arm of a comparison start under the lane's exclusive \
         lock, which refuses the stand-in's shared lock"
    );
}

#[test]
fn a_relative_kani_target_directory_holds_the_build_where_it_resolves_from_the_top() {
    let fixture = BatchLane::new();
    let step = fixture.run("pr", &[("RUNNER_TEMP", "../beside")]);
    assert_eq!(step.code, Some(0), "{step:?}");
    let record = "beside/kani-target/kani/stub/debug/libkestrike.d";
    assert!(
        exists(&fixture.lane.path(record)),
        "the last batch left no record where the name resolves from the top"
    );
    assert!(
        !exists(&fixture.top.join("crates/beside")),
        "the listing built where the name resolves from the package's directory"
    );
}

#[test]
fn a_kani_target_directory_in_the_checkout_fails_the_lane_ahead_of_provisioning() {
    let fixture = BatchLane::new();
    let top = fs::canonicalize(&fixture.top).expect("the top resolves");
    let inside = top.join("target/tmp");
    let linked = fixture.lane.path("linked");
    symlink(&inside, &linked).expect("the link beside the top is made");
    for named in [&inside, &linked] {
        let step = fixture.run("pr", &[("RUNNER_TEMP", &named.display().to_string())]);
        assert_eq!(step.code, Some(1), "{named:?} {step:?}");
        assert_eq!(
            fixture.lane.read("evidence/failure.txt"),
            format!(
                "the Kani target directory {}/kani-target stands in the checkout {}; set \
                 RUNNER_TEMP or TMPDIR to a directory outside it\n",
                inside.display(),
                top.display()
            ),
            "{named:?}"
        );
        assert!(
            !exists(&fixture.evidence.join("provision.txt")) && !exists(&inside),
            "the lane provisioned or built with its target directory in the checkout: {named:?}"
        );
    }
}

/// The lane refuses a checkout below the directory it removes and a checkout that is that
/// directory: the default target holds the first, the linked target the second.
#[test]
fn a_checkout_in_the_directory_the_kani_lane_removes_fails_the_lane_and_keeps_its_files() {
    let mut fixture = BatchLane::new();
    let harness = fixture.pr[0][0].clone();
    let above = fs::canonicalize(fixture.lane.dir())
        .expect("the lane's directory resolves")
        .join("kani-target/kani");
    let top = above.join("kani");
    made(&above);
    fs::rename(&fixture.top, &top).expect("the checkout moves");
    fixture.top = super::tools_in(top.clone());
    let linked = fixture.lane.path("linked");
    made(&linked);
    symlink(&above, linked.join("kani-target")).expect("the link to the target is made");
    let linked = linked.display().to_string();
    let plain: &[(&str, &str)] = &[];
    let behind_the_link = [("RUNNER_TEMP", linked.as_str())];
    let rows = [(plain, &above), (&behind_the_link[..], &top)];
    for (overrides, removed) in rows {
        for compare in [false, true] {
            let step = if compare {
                fixture.compared(&harness, overrides)
            } else {
                fixture.run("pr", overrides)
            };
            assert_eq!(step.code, Some(1), "{removed:?} {compare} {step:?}");
            assert_eq!(
                fixture.lane.read("evidence/failure.txt"),
                format!(
                    "the checkout {} stands in {}, which the lane removes ahead of its build; \
                     set RUNNER_TEMP or TMPDIR to a directory whose kani-target/kani holds no \
                     checkout\n",
                    top.display(),
                    removed.display()
                ),
                "{removed:?} {compare}"
            );
            assert_eq!(
                read_file(&top.join("tracked.txt")),
                "clean\n",
                "the lane removed the checkout it runs in: {removed:?} {compare}"
            );
            assert!(
                !exists(&fixture.evidence.join("provision.txt")),
                "the lane provisioned: {removed:?} {compare}"
            );
        }
    }
}

/// Command substitution strips a path's trailing line feeds, which names a sibling directory.
#[test]
fn a_line_feed_in_the_path_of_the_kani_target_directory_or_of_the_checkout_fails_the_lane() {
    let mut fixture = BatchLane::new();
    let harness = fixture.pr[0][0].clone();
    let dir = fs::canonicalize(fixture.lane.dir()).expect("the lane's directory resolves");
    let sibling = dir.join("cache/kani/unrelated");
    made(sibling.parent().expect("the file has a directory"));
    written(&sibling, "a file of another build\n");
    let held = fixture.lane.path("held");
    made(&held);
    let named = dir.join("cache\n");
    symlink(&named, held.join("kani-target")).expect("the link to the target is made");
    let held = held.display().to_string();
    let ended = dir.join("top\n");
    for checkout in [false, true] {
        if checkout {
            fs::rename(&fixture.top, &ended).expect("the checkout moves");
            fixture.top = super::tools_in(ended.clone());
        }
        let (overrides, placed): (&[(&str, &str)], _) = if checkout {
            (&[], dir.join("kani-target"))
        } else {
            (&[("RUNNER_TEMP", &held)], named.clone())
        };
        let refusal = format!(
            "the path of the Kani target directory {} or of the checkout {} holds a line feed\n",
            fixture.lane.quoted(&placed),
            fixture.lane.quoted(&fixture.top)
        );
        for compare in [false, true] {
            let step = if compare {
                fixture.compared(&harness, overrides)
            } else {
                fixture.run("pr", overrides)
            };
            assert_eq!(step.code, Some(1), "{checkout} {compare} {step:?}");
            assert_eq!(
                fixture.lane.read("evidence/failure.txt"),
                refusal,
                "{checkout} {compare}"
            );
            assert!(
                exists(&sibling),
                "the lane removed a build of the directory beside the one its target names: \
                 {checkout} {compare}"
            );
            assert!(
                !exists(&fixture.evidence.join("provision.txt")),
                "the lane provisioned: {checkout} {compare}"
            );
        }
    }
}

/// Because the lane removes a directory beneath its target, it rejects targets that another user owns or can write
/// to, and targets whose `kani` directory holds the evidence.
#[test]
fn a_kani_target_directory_of_another_or_over_the_evidence_fails_the_lane_ahead_of_its_removal() {
    let fixture = BatchLane::new();
    let harness = fixture.pr[0][0].clone();
    let dir = fs::canonicalize(fixture.lane.dir()).expect("the lane's directory resolves");
    let open = [("group", 0o775), ("all", 0o757)].map(|(name, mode)| {
        let target = dir.join(name).join("kani-target");
        made(&target.join("kani"));
        fs::write(target.join("kani/kept"), "kept\n").expect("an entry of another's work");
        fs::set_permissions(&target, fs::Permissions::from_mode(mode)).expect("the mode is set");
        target
    });
    let linked = dir.join("linked");
    made(&linked);
    symlink("/usr", linked.join("kani-target")).expect("the link to another's directory is made");
    let another = |target: &Path| {
        format!(
            "the lane removes a directory in the Kani target directory {}, and another user owns it or the \
             link that names it, or its group or every user can write it; set RUNNER_TEMP or TMPDIR to a \
             directory of your own\n",
            target.display()
        )
    };
    let inside = dir.join("kani-target/kani/evidence");
    made(&inside);
    fs::write(inside.join("kani-baseline.md"), "kept\n").expect("a record of the evidence");
    let rows = [
        ("RUNNER_TEMP", dir.join("group"), another(&open[0])),
        ("RUNNER_TEMP", dir.join("all"), another(&open[1])),
        ("RUNNER_TEMP", linked, another(Path::new("/usr"))),
        (
            "EVIDENCE",
            inside.clone(),
            format!(
                "the evidence directory {} stands in {}, which the lane removes ahead of its build; set \
                 RUNNER_TEMP or TMPDIR to another directory\n",
                inside.display(),
                dir.join("kani-target/kani").display()
            ),
        ),
    ];
    for (name, value, refusal) in &rows {
        let value = value.to_str().expect("the path is UTF-8");
        let evidence = if *name == "EVIDENCE" {
            &inside
        } else {
            &fixture.evidence
        };
        for compare in [false, true] {
            let step = if compare {
                fixture.compared(&harness, &[(name, value)])
            } else {
                fixture.run("pr", &[(name, value)])
            };
            assert_eq!(step.code, Some(1), "{value} {compare} {step:?}");
            assert_eq!(
                &read_file(&evidence.join("failure.txt")),
                refusal,
                "{compare}"
            );
            assert!(
                !exists(&evidence.join("provision.txt")),
                "{value} {compare}"
            );
        }
    }
    for kept in [
        open[0].join("kani/kept"),
        open[1].join("kani/kept"),
        inside.join("kani-baseline.md"),
    ] {
        assert_eq!(read_file(&kept), "kept\n", "{}", kept.display());
    }
}

/// `rm --one-file-system` enters a bind mount of the directory's own file system.
#[test]
fn a_kani_lane_ends_ahead_of_the_removal_of_a_directory_that_holds_a_mount() {
    const ID: &str = "rust_lane_checkers::kani::batches::a_kani_lane_ends_ahead_of_the_removal_of_a_directory_that_holds_a_mount";
    let fixture = BatchLane::new();
    let held = "kani-target/kani/held";
    let command = fixture.lane.over_mount(&fixture.command("pr", &[]), held);
    let step = fixture.lane.run(command);
    let root = fs::canonicalize(fixture.lane.dir()).expect("the lane's directory resolves");
    let tree = root.join("kani-target/kani");
    if fixture.lane.mount_kept(&step, "evidence", held, &tree) {
        println!("body ran {ID}");
    }
}

fn batch_files(total: usize, index: usize) -> [(&'static str, String); 3] {
    let stem = if total == 1 {
        "kani".to_owned()
    } else {
        format!("kani-{index}")
    };
    ["argv", "txt", "exit"].map(|kind| (kind, format!("{stem}.{kind}")))
}

fn listed_batches(fixture: &BatchLane) -> Vec<String> {
    let pattern = Regex::new(r"\Akani(?:-.*)?\.(?:argv|txt|exit)\z").expect("the pattern compiles");
    names(&fixture.evidence, "kani", "")
        .into_iter()
        .filter(|name| pattern.is_match(name))
        .collect()
}

fn expected_files(total: usize, indices: impl Iterator<Item = usize>) -> Vec<String> {
    let mut files: Vec<_> = indices
        .flat_map(|index| batch_files(total, index).map(|(_, name)| name))
        .collect();
    files.sort_unstable();
    files
}

#[track_caller]
fn assert_digests(lane: &Lane, entry: &Value, total: usize, index: usize) {
    let expected = object(
        batch_files(total, index)
            .into_iter()
            .map(|(kind, name)| {
                let path = lane.path(&format!("evidence/{name}"));
                (kind, text(hexdigest(&lane.bytes(&path))))
            })
            .collect(),
    );
    let recorded = member(entry, "digests");
    assert!(
        equal(recorded, &expected),
        "batch {index}: recorded {recorded:?}, want {expected:?}"
    );
}

#[test]
fn kani_batch_digests_require_regular_artifacts_in_the_held_tree() {
    for (total, index) in [(1, 1), (2, 2)] {
        let lane = Lane::new();
        made(&lane.path("evidence"));
        let files = batch_files(total, index);
        let entry = object(vec![(
            "digests",
            object(
                files
                    .iter()
                    .map(|(kind, _)| (*kind, text(hexdigest(kind.as_bytes()))))
                    .collect(),
            ),
        )]);
        for (kind, name) in &files {
            written(&lane.path(&format!("evidence/{name}")), kind);
        }
        for (kind, name) in files {
            refuse_evidence_aliases(&lane, &format!("evidence/{name}"), kind.as_bytes(), || {
                assert_digests(&lane, &entry, total, index);
            });
        }
    }
}

fn names_in(entry: &Value) -> Vec<String> {
    items(member(entry, "harnesses"))
        .iter()
        .map(string)
        .collect()
}

fn second(entry: &Value, name: &str) -> f64 {
    let Value::Float(number) = member(entry, name) else {
        panic!("{name} does not record seconds: {entry:?}")
    };
    assert!(number.is_finite());
    *number
}

fn scheduled_total(script: &str) -> u64 {
    u64::try_from(measured_run(script, "KANI"))
        .expect("the measured seconds fit")
        .checked_mul(2)
        .expect("twice the measured seconds fit")
}

#[test]
fn the_kani_lane_runs_each_batch_in_order_in_its_own_process_and_records_it() {
    let fixture = BatchLane::new();
    let script = read_file(&checkout("scripts/rust-lane.sh"));
    let kani = function(&script, "kani");
    let minutes =
        Regex::new("KANI_TOTAL=\"\\$\\{KANI_TOTAL:-(\\d+)m\\}\"").expect("the pattern compiles");
    let matches: Vec<_> = minutes.captures_iter(kani).collect();
    assert_eq!(
        matches.len(),
        1,
        "the pr total is the lane's one total in minutes"
    );
    let pr_total = matches[0][1]
        .parse::<u64>()
        .expect("the total is a minute count")
        .checked_mul(60)
        .expect("the total fits");
    for (profile, planned, workers, total) in [
        ("pr", &fixture.pr, 2, pr_total),
        ("scheduled", &fixture.scheduled, 4, scheduled_total(&script)),
    ] {
        let step = fixture.run(profile, &[]);
        let report = fixture.report(&step);
        assert_eq!(&fixture.ran(), planned, "{profile}: {step:?}");
        assert_eq!(
            listed_batches(&fixture),
            expected_files(planned.len(), 1..=planned.len())
        );
        let run = fixture.record(RECORD);
        let recorded = items(member(&run, "runs"));
        assert_eq!(&recorded.iter().map(names_in).collect::<Vec<_>>(), planned);
        assert_eq!(
            member(&run, "count"),
            &count(u64::try_from(planned.len()).expect("the count fits"))
        );
        assert_eq!(member(&run, "complete"), &Value::Bool(true));
        assert_eq!(member(&run, "timeout"), &Value::Null);
        assert_eq!(member(&run, "workers"), &count(workers));
        assert_eq!(member(&run, "total"), &count(total));
        for (index, entry) in (1..).zip(recorded) {
            assert_digests(&fixture.lane, entry, planned.len(), index);
            assert!(second(entry, "start") <= second(entry, "end"), "{entry:?}");
        }
        assert_eq!(
            (step.code, member(&report, "code")),
            (Some(0), &count(0)),
            "{step:?} {report:?}"
        );
    }
    let planned = &fixture.scheduled;
    for dirty in [false, true] {
        if dirty {
            fixture.dirty();
        }
        let step = fixture.run("scheduled", &[("STUB_FAIL", &planned[0][0])]);
        let report = fixture.report(&step);
        assert_eq!(
            &fixture.ran(),
            planned,
            "a failed batch stopped the batches after it"
        );
        assert!(
            !step.stdout.contains("the run stops at this batch"),
            "{step:?}"
        );
        assert_eq!(
            (step.code, member(&report, "harnesses")),
            (Some(1), &object(vec![])),
            "{report:?}"
        );
        if dirty {
            assert_changed_tree(&report);
        } else {
            assert_eq!(member(&report, "code"), &count(1), "{report:?}");
            assert!(
                string(member(&report, "reason"))
                    .contains(&format!("(batch 1 of {})", planned.len())),
                "{report:?}"
            );
        }
        assert_eq!(
            member(&fixture.record(RECORD), "complete"),
            &Value::Bool(true)
        );
    }
    let step = fixture.run("pr", &[]);
    assert_changed_tree(&fixture.report(&step));
}

#[track_caller]
fn assert_changed_tree(report: &Value) {
    assert!(
        string(member(report, "reason")).contains("records a tree whose tracked files differed"),
        "{report:?}"
    );
}

#[test]
fn the_kani_lane_states_what_each_batch_and_the_run_took_beside_their_limits() {
    let fixture = BatchLane::new();
    let planned = &fixture.scheduled;
    let total = scheduled_total(&read_file(&checkout("scripts/rust-lane.sh")));
    let step = fixture.run("scheduled", &[("STUB_SLOW", &planned[0][0])]);
    fixture.report(&step);
    assert_eq!(&fixture.ran(), planned);
    let line =
        Regex::new(r"\A(\S+) took (\d+) s of its (\S+) deadline\z").expect("the pattern compiles");
    let took: Vec<_> = step
        .stdout
        .lines()
        .filter(|line| line.starts_with("kani") && line.contains(" took "))
        .map(|text| {
            line.captures(text)
                .unwrap_or_else(|| panic!("{text:?}: {step:?}"))
        })
        .collect();
    let stems: Vec<_> = (1..=planned.len())
        .map(|index| format!("kani-{index}"))
        .chain(["kani-run".to_owned()])
        .collect();
    assert_eq!(
        took.iter().map(|line| &line[1]).collect::<Vec<_>>(),
        stems,
        "{step:?}"
    );
    let seconds: Vec<u32> = took
        .iter()
        .map(|line| line[2].parse().expect("the seconds fit"))
        .collect();
    let (&overall, batches) = seconds.split_last().expect("the run states its seconds");
    assert!(
        batches[0] >= 2,
        "the first batch's figure holds its two seconds"
    );
    assert!(
        batches.iter().copied().map(u64::from).sum::<u64>() <= u64::from(overall),
        "a batch states its own seconds: {seconds:?}"
    );
    let run = fixture.record(RECORD);
    let recorded = items(member(&run, "runs"));
    let indices: Vec<Value> = (1..=u64::try_from(planned.len()).expect("the count fits"))
        .map(count)
        .collect();
    assert_eq!(
        recorded
            .iter()
            .map(|entry| member(entry, "index").clone())
            .collect::<Vec<_>>(),
        indices
    );
    for (&spent, entry) in batches.iter().zip(recorded) {
        let (start, end) = (second(entry, "start"), second(entry, "end"));
        assert!(
            f64::from(spent) < end - start + 1.001,
            "a batch states the seconds of its own interval: {spent}, {entry:?}"
        );
    }
    assert!(
        overall >= 2,
        "the run's figure holds the first batch's two seconds"
    );
    let limit = Regex::new(r"\A([0-9]+)s\z").expect("the pattern compiles");
    let limits: Vec<u64> = took[..batches.len()]
        .iter()
        .map(|line| {
            limit
                .captures(&line[3])
                .unwrap_or_else(|| panic!("a batch's limit is in whole seconds: {}", &line[3]))[1]
                .parse()
                .expect("seconds are a count")
        })
        .collect();
    assert!(limits[0] <= total, "{limits:?} of {total}");
    assert!(
        limits.windows(2).all(|pair| pair[0] >= pair[1]),
        "a batch's limit is what the total left it: {limits:?}"
    );
    assert!(
        limits[1]
            <= limits[0]
                .checked_sub(2)
                .expect("the first batch had two seconds"),
        "the total left the second batch less the first one's two seconds"
    );
    assert_eq!(
        took.last().expect("the lane reports its total")[3],
        format!("{total}s")
    );
    let step = fixture.run("pr", &[("KANI_TOTAL", "7m")]);
    fixture.report(&step);
    let line = step
        .stdout
        .lines()
        .find(|line| line.starts_with("kani-run took "))
        .expect("the run states its total deadline");
    assert!(line.contains(" of its 7m deadline"), "{line}");
}

#[test]
fn the_kani_scheduled_total_holds_twice_the_longest_scheduled_run_of_the_class_its_job_runs_on() {
    let fixture = BatchLane::new();
    let script = read_file(&checkout("scripts/rust-lane.sh"));
    let step = fixture.run("scheduled", &[]);
    fixture.report(&step);
    assert_eq!(
        member(&fixture.record(RECORD), "total"),
        &count(scheduled_total(&script))
    );
    super::super::tlc::assert_names_the_class_of("kani", &measured_comment(&script, "KANI"));
}

#[test]
fn a_kani_total_that_runs_out_in_a_later_batch_credits_nothing_and_leaves_no_process() {
    for dirty in [false, true] {
        assert_timed_out(dirty);
    }
}

fn assert_timed_out(dirty: bool) {
    let (batch, given) = timed_out(dirty, &[], "");
    // The tool gives the write of its limit line one second and goes on to its stop, so the
    // batch's file holds that line, with the lane's limit, or no line of the tool's.
    // `kani-2.exit` holds the stop either way.
    let said = super::said(&batch);
    assert!(
        said.is_empty() || said == [format!("deadline: cargo passed {given}; stopping it")],
        "the timeout names another limit than the lane's {given}: {batch:?}"
    );
}

/// Where the write of the tool's limit line can succeed, the second batch's file holds that
/// line, whole, with the limit the lane gave the batch, and no other line of the tool's. The
/// batch's stand-in stays at its `TERM` until that file, its own standard error and the tool's,
/// holds a line of the tool's, as [`SAID`] states, so the tool lives until its line is written.
/// A tool that writes no limit line fails the case at the batch's file.
#[test]
fn a_timed_out_kani_batch_s_file_holds_the_tool_s_limit_line_where_the_write_of_it_can_succeed() {
    let (batch, given) = timed_out(false, &[("STUB_SAID", SAID)], "");
    assert_eq!(
        super::said(&batch),
        [format!("deadline: cargo passed {given}; stopping it")],
        "{batch:?}"
    );
}

/// A Kani total that runs out in a batch whose tool writes its limit line where nobody reads
/// still credits nothing and leaves no process: the lane's launcher gives the tool a full pipe
/// with an idle reader as its standard error, as [`unread`] states, the batch's file holds no
/// line of the tool's, and [`timed_out`] holds the stop as it does where the line is written.
#[test]
fn a_kani_total_that_runs_out_where_nobody_reads_the_tool_s_line_credits_nothing() {
    let (_held, taking) = crate::lane_supervise::full();
    let (batch, _) = timed_out(false, &[], &unread(&taking));
    assert_eq!(super::said(&batch), Vec::<&str>::new(), "{batch:?}");
}

/// `timed_out` runs the scheduled profile under a total of twenty seconds with a first batch of
/// two seconds and a second batch that hangs, beside `overrides` and under a launcher with
/// `ahead` as its lines ahead of the tool's start, and holds the stop: the lane's failure with
/// no harness credited, the two batches' files, `124` in `kani-2.exit`, the run record's
/// timeout and no process left. It returns what `kani-2.txt` holds and the limit the lane gave
/// the second batch, which the lane states in the line it prints behind the batch.
fn timed_out(dirty: bool, overrides: &[(&str, &str)], ahead: &str) -> (String, u32) {
    let fixture = BatchLane::new();
    if !ahead.is_empty() {
        fixture.led(ahead);
    }
    if dirty {
        fixture.dirty();
    }
    let planned = &fixture.scheduled;
    let evidence = &fixture.evidence;
    made(evidence);
    made(&evidence.join("kani-target"));
    written(&evidence.join("kani-baseline.md"), "kept\n");
    let earlier = planned
        .len()
        .checked_add(2)
        .expect("the extended batch count fits");
    for name in expected_files(earlier, 1..=earlier).into_iter().chain(
        [
            "kani.argv",
            RECORD,
            "report.json",
            "receipt.json",
            "credit.json",
            "exit.txt",
            "failure.txt",
        ]
        .map(str::to_owned),
    ) {
        written(
            &evidence.join(&name),
            if name.ends_with(".json") {
                "{\"credited\": true, \"code\": 0}\n"
            } else {
                "0\n"
            },
        );
    }
    let mut set = vec![
        ("STUB_SLOW", planned[0][0].as_str()),
        ("STUB_HANG", planned[1][0].as_str()),
        ("KANI_TOTAL", "20s"),
    ];
    set.extend(overrides.iter().copied());
    let step = fixture.run("scheduled", &set);
    let report = fixture.report(&step);
    assert_eq!(fixture.ran(), planned[..2]);
    no_survivors(&fixture);
    assert_eq!(
        (
            step.code,
            member(&report, "credited"),
            member(&report, "harnesses")
        ),
        (Some(1), &Value::Bool(false), &object(vec![])),
        "{report:?}"
    );
    if dirty {
        assert_changed_tree(&report);
    } else {
        assert_eq!(member(&report, "code"), &count(3), "{report:?}");
        assert!(
            string(member(&report, "reason")).contains("interrupted (exit 124)"),
            "{report:?}"
        );
    }
    let took = Regex::new(r"(?m)^kani-2 took \d+ s of its (\d+)s deadline$")
        .expect("the pattern compiles");
    let given: u32 = took
        .captures(&step.stdout)
        .unwrap_or_else(|| panic!("the lane states the second batch's limit: {step:?}"))[1]
        .parse()
        .expect("the given limit fits");
    let batch = fixture.lane.read("evidence/kani-2.txt");
    let run = fixture.record(RECORD);
    let ran = items(member(&run, "runs"));
    let (start, end) = (second(&ran[0], "start"), second(&ran[0], "end"));
    assert!(end - start >= 2.0, "{:?}", ran[0]);
    assert!(
        f64::from(given) <= (20.0 - end).trunc(),
        "{given}: {:?}",
        ran[0]
    );
    assert!(given > 0);
    assert_eq!(
        listed_batches(&fixture),
        expected_files(planned.len(), 1..=2)
    );
    assert_eq!(fixture.lane.read("evidence/kani-2.exit"), "124\n");
    assert_eq!(
        (ran.len(), member(&run, "timeout"), member(&run, "complete")),
        (2, &count(2), &Value::Bool(false))
    );
    assert!(
        !exists(&evidence.join("credit.json")),
        "an earlier credit stayed beside the timed-out run"
    );
    assert!(
        evidence.join("kani-target").is_dir() && evidence.join("kani-baseline.md").is_file(),
        "the cleanup removed a file of no batch"
    );
    assert_eq!(
        member(
            member(&fixture.record("receipt.json"), "selection"),
            "credited"
        ),
        &Value::Bool(false)
    );
    (batch, given)
}

fn no_survivors(fixture: &BatchLane) {
    crate::rust_lane_deadline::await_untracked(&fixture.lane, 0);
    assert_eq!(
        tracked(&fixture.lane),
        Vec::new(),
        "a process of the Kani lane survived"
    );
}

#[test]
fn a_kani_batch_that_exits_125_starts_no_batch_behind_it() {
    const NOT_MARKED_COMPLETE: &str = "run record is not marked complete";
    for (code, signal, refusal) in [
        ("125", None, (2, "tool failure", NOT_MARKED_COMPLETE)),
        ("129", Some("HUP"), (2, "tool failure", NOT_MARKED_COMPLETE)),
        ("130", None, (3, "timeout", "interrupted (exit 130)")),
        (
            "137",
            Some("KILL"),
            (2, "tool failure", NOT_MARKED_COMPLETE),
        ),
        ("143", None, (3, "timeout", "interrupted (exit 143)")),
    ] {
        assert_batch_ends_the_run(&BatchLane::new(), "scheduled", 0, code, signal, refusal);
    }
    let fixture = BatchLane::new();
    let before_last = fixture
        .pr
        .len()
        .checked_sub(2)
        .expect("the pr profile plans two batches");
    assert!(before_last > 0, "the pr profile plans three batches");
    assert_batch_ends_the_run(
        &fixture,
        "pr",
        before_last,
        "137",
        Some("KILL"),
        (2, "tool failure", NOT_MARKED_COMPLETE),
    );
}

fn assert_batch_ends_the_run(
    fixture: &BatchLane,
    profile: &str,
    at: usize,
    code: &str,
    signal: Option<&str>,
    refusal: (u64, &str, &str),
) {
    let planned = fixture.planned(profile);
    let through = at.checked_add(1).expect("the batch number fits");
    assert!(
        planned.len() > through,
        "the {profile} profile plans a batch behind batch {through}"
    );
    let row = format!("{code} at batch {through} of {profile}");
    let ends = ending(planned[at][0].as_str(), code, signal);
    let step = match signal {
        Some("HUP") => fixture.run_from(&[], profile, &ends, &[libc::SIGHUP]),
        _ => fixture.run(profile, &ends),
    };
    assert_eq!(fixture.ran(), planned[..through], "{row}: {step:?}");
    no_survivors(fixture);
    let stopped = format!("kani-{through} exited {code}; the run stops at this batch");
    assert!(
        step.stdout.lines().any(|line| line == stopped),
        "{row}: {step:?}"
    );
    let failure = fixture.lane.read("evidence/failure.txt");
    assert!(
        failure.starts_with("the Kani judgment refused: ")
            && failure.ends_with(&format!(" ({stopped})\n")),
        "{row}: {failure}"
    );
    assert_refused(fixture, &step, &row, refusal);
    assert_eq!(
        listed_batches(fixture),
        expected_files(planned.len(), 1..=through),
        "{row}"
    );
    assert_eq!(
        fixture.lane.read(&format!("evidence/kani-{through}.exit")),
        format!("{code}\n"),
        "{row}"
    );
    let run = fixture.record(RECORD);
    assert_eq!(
        (
            items(member(&run, "runs")).len(),
            member(&run, "timeout"),
            member(&run, "complete")
        ),
        (through, &Value::Null, &Value::Bool(false)),
        "{row}"
    );
}

fn ending<'a>(
    named: &'a str,
    code: &'a str,
    signal: Option<&'a str>,
) -> [(&'static str, &'a str); 2] {
    match signal {
        Some(signal) => [("STUB_KILLED", named), ("STUB_SIGNAL", signal)],
        None => [("STUB_EXITED", named), ("STUB_EXIT_CODE", code)],
    }
}

fn assert_refused(fixture: &BatchLane, step: &Run, row: &str, refusal: (u64, &str, &str)) {
    let (judged, completion, reason) = refusal;
    let report = fixture.report(step);
    assert_eq!(
        (
            step.code,
            member(&report, "credited"),
            member(&report, "harnesses"),
            member(&report, "code")
        ),
        (
            Some(1),
            &Value::Bool(false),
            &object(vec![]),
            &count(judged)
        ),
        "{row}: {report:?}"
    );
    assert!(
        string(member(&report, "reason")).contains(reason),
        "{row}: {report:?}"
    );
    let receipt = fixture.record("receipt.json");
    assert_eq!(
        (
            member(member(&receipt, "selection"), "credited"),
            string(member(&receipt, "completion"))
        ),
        (&Value::Bool(false), completion.to_owned()),
        "{row}: {receipt:?}"
    );
}

#[test]
fn a_kani_batch_that_fails_behind_its_whole_output_is_refused_by_its_exit_code() {
    let fixture = BatchLane::new();
    let planned = &fixture.pr;
    let last = planned
        .len()
        .checked_sub(1)
        .expect("the pr profile plans a batch");
    assert!(last > 0, "the pr profile plans two batches");
    for (at, code, signal) in [
        (0, "126", None),
        (0, "128", None),
        (0, "131", None),
        (0, "136", None),
        (0, "138", None),
        (0, "142", None),
        (0, "144", None),
        (last, "137", Some("KILL")),
    ] {
        let mut ends = vec![("STUB_WHOLE", "1")];
        ends.extend(ending(planned[at][0].as_str(), code, signal));
        let step = fixture.run("pr", &ends);
        assert_eq!(&fixture.ran(), planned, "{code}: {step:?}");
        no_survivors(&fixture);
        let number = at.checked_add(1).expect("the batch number fits");
        let reason = format!(
            "the run exited {code} (batch {number} of {})",
            planned.len()
        );
        assert_refused(&fixture, &step, code, (2, "tool failure", &reason));
        let stopped: Vec<_> = step
            .stdout
            .lines()
            .filter(|line| line.ends_with("the run stops at this batch"))
            .collect();
        let suffix = if signal.is_some() {
            let line = format!("kani-{number} exited {code}; the run stops at this batch");
            assert_eq!(stopped, [line.as_str()], "{code}: {step:?}");
            format!(" ({line})")
        } else {
            assert_eq!(stopped, [""; 0], "{code}: {step:?}");
            String::new()
        };
        let failure = fixture.lane.read("evidence/failure.txt");
        assert!(
            failure.starts_with("the Kani judgment refused: ")
                && failure.ends_with(&format!("{reason}{suffix}\n")),
            "{code}: {failure}"
        );
        assert_eq!(
            fixture.lane.read(&format!("evidence/kani-{number}.exit")),
            format!("{code}\n")
        );
        let run = fixture.record(RECORD);
        assert_eq!(
            (
                items(member(&run, "runs")).len(),
                member(&run, "timeout"),
                member(&run, "complete")
            ),
            (planned.len(), &Value::Null, &Value::Bool(true)),
            "{code}"
        );
    }
}

/// `killed_batch` runs the pr profile with the stand-in's row `stub` on its first batch, which
/// ends the lane's wait for that batch with 137, and returns the batch's end file and the lines the
/// lane wrote about a 137.
fn killed_batch(stub: &str) -> (String, Vec<String>) {
    let fixture = BatchLane::new();
    let planned = &fixture.pr;
    assert!(planned.len() > 1, "the pr profile plans two batches");
    let step = fixture.run("pr", &[(stub, &planned[0][0])]);
    no_survivors(&fixture);
    assert_eq!(
        (
            step.code,
            fixture.lane.read("evidence/kani-1.exit").as_str()
        ),
        (Some(1), "137\n"),
        "{step:?}"
    );
    assert_eq!(
        fixture.ran(),
        planned[..1],
        "the run stops at the batch whose wait returned 137: {step:?}"
    );
    assert_eq!(
        fixture.lane.read("evidence/exit.txt"),
        "2\n",
        "the judge runs behind the stop: {step:?}"
    );
    let said = step
        .stdout
        .lines()
        .filter(|line| line.contains(" ended with 137"));
    (
        fixture.lane.read("evidence/kani-1.end"),
        said.map(str::to_owned).collect(),
    )
}

#[test]
fn a_kani_batch_that_sigkill_ends_under_its_supervisor_reads_as_the_command_s_end() {
    assert_eq!(
        killed_batch("STUB_KILLED"),
        (
            "signal 9\n".to_owned(),
            vec![
                "kani-1 ended with 137: SIGKILL ended the command, and its supervisor stated that end"
                    .to_owned()
            ]
        )
    );
}

#[test]
fn a_kani_batch_whose_supervisor_sigkill_ends_reads_as_the_supervisor_s_end() {
    assert_eq!(
        killed_batch("STUB_ORPHANED"),
        (
            String::new(),
            vec![
                "kani-1 ended with 137 and no end of its command stated: SIGKILL ended the \
                 supervisor, and the command may still run"
                    .to_owned()
            ]
        )
    );
}

fn observe_stop(fixture: &BatchLane, child: Running, bound: Duration) {
    let begun = Instant::now();
    while !child.ended() {
        assert!(
            begun.elapsed() < bound,
            "the lane did not stop within {bound:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fixture.lane.read("evidence/exit.txt"), "143\n");
    no_survivors(fixture);
    let (status, stdout, stderr) = child.wait(HANG);
    assert_eq!(
        status.code(),
        Some(143),
        "the stopped lane's own exit: {status:?}\n{stdout}\n{stderr}"
    );
}

fn wait_for_batch(fixture: &BatchLane, lane: &Running) -> libc::pid_t {
    let begun = Instant::now();
    loop {
        if let Some(pid) = pid_record(&fixture.lane, "pids").and_then(|pids| pids.first().copied())
        {
            return pid;
        }
        assert!(
            !lane.ended(),
            "the lane exited before its batch wrote its PID"
        );
        assert!(begun.elapsed() < HANG, "the batch never wrote its PID");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_kani_run_record_holds_each_batch_as_its_child_exits() {
    run_record_at_a_stop(false);
}

#[test]
fn the_kani_run_record_holds_each_batch_where_the_test_inherits_sigterm_ignored() {
    run_record_at_a_stop(true);
}

fn run_record_at_a_stop(ignored: bool) {
    let fixture = BatchLane::new();
    let planned = &fixture.scheduled;
    let mut command = fixture.command("scheduled", &[("STUB_HANG", &planned[1][0])]);
    if ignored {
        ignoring(&mut command, libc::SIGTERM);
    }
    defaulted(&mut command, &[libc::SIGTERM]);
    let child = fixture.lane.start(command);
    wait_for_batch(&fixture, &child);
    let run = fixture.record(RECORD);
    let recorded = items(member(&run, "runs"));
    assert_eq!(
        recorded
            .iter()
            .map(|entry| member(entry, "index"))
            .collect::<Vec<_>>(),
        [&count(1)]
    );
    assert_eq!(member(&run, "complete"), &Value::Bool(false));
    assert_eq!(member(&run, "timeout"), &Value::Null);
    assert_digests(&fixture.lane, &recorded[0], planned.len(), 1);
    assert_eq!(names_in(&recorded[0]), planned[0]);
    let group = -libc::pid_t::try_from(child.pid()).expect("the child's group fits pid_t");
    // SAFETY: `Lane::start` makes the child's group, and the held child keeps its PID until wait.
    assert_eq!(
        unsafe { libc::kill(group, libc::SIGTERM) },
        0,
        "the lane's group takes SIGTERM"
    );
    observe_stop(&fixture, child, HANG);
    assert!(
        !exists(&fixture.evidence.join("credit.json"))
            && !exists(&fixture.evidence.join("report.json"))
    );
}

#[test]
fn a_stop_while_a_finished_batch_drains_leaves_no_process() {
    for stop in [libc::SIGINT, libc::SIGTERM] {
        stop_during_drain(stop, false);
    }
}

#[test]
fn a_stop_during_a_drain_leaves_no_process_where_the_test_inherits_sigterm_ignored() {
    for stop in [libc::SIGINT, libc::SIGTERM] {
        stop_during_drain(stop, true);
    }
}

fn stop_during_drain(stop: libc::c_int, ignored: bool) {
    const SIGINT_GRACE: Duration = Duration::from_millis(7500);
    let fixture = BatchLane::new();
    let mut command = fixture.command("scheduled", &[("STUB_LINGER", &fixture.scheduled[0][0])]);
    if ignored {
        ignoring(&mut command, libc::SIGTERM);
    }
    defaulted(&mut command, &[libc::SIGINT, libc::SIGTERM]);
    let child = fixture.lane.start(command);
    let left = wait_for_batch(&fixture, &child);
    let leader = Stat::read(left)
        .expect("the process table is readable")
        .expect("the lingering process exists")
        .group;
    assert!(
        leader > 0 && leader != left,
        "{left} belongs to the batch's group"
    );
    let begun = Instant::now();
    loop {
        assert!(begun.elapsed() < HANG, "batch 1 did not record drain TERM");
        assert!(!child.ended(), "the lane exited before the drain marker");
        if let Some(termed) = pid_record(&fixture.lane, "pids.drain")
            && !termed.is_empty()
        {
            assert_eq!(termed, [left], "the owned member acknowledges drain TERM");
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(
        !exists(&fixture.evidence.join("kani-1.exit")),
        "the drain ended before the stop"
    );
    assert_eq!(
        tracked(&fixture.lane)
            .iter()
            .filter_map(|(pid, _)| (*pid == left).then_some(*pid))
            .collect::<Vec<_>>(),
        [left],
        "the process left the group before the stop"
    );
    assert!(!child.ended(), "the lane ended before the stop");
    signal(child.pid(), stop);
    observe_stop(&fixture, child, SIGINT_GRACE);
    assert!(
        !exists(&fixture.evidence.join("kani-1.exit"))
            && !exists(&fixture.evidence.join("report.json"))
    );
}

const LOGS: [&str; 6] = [
    "config.txt",
    "identity.txt",
    "inventory.txt",
    "judged.txt",
    "list.txt",
    "provision.txt",
];

const KEPT: &str = "token-of-the-link-s-target";

const UNSHOWN: &str = "list: list.txt in the evidence is a link or a file this step did not create; \
                       the lane prints none of its lines\n";

#[test]
fn a_link_left_at_a_log_name_of_the_kani_lane_keeps_its_target_s_bytes() {
    for hard in [false, true] {
        let fixture = BatchLane::new();
        let outside = fixture.lane.path("outside");
        made(&fixture.evidence);
        made(&outside);
        for name in LOGS {
            let (kept, planted) = (outside.join(name), fixture.evidence.join(name));
            written(&kept, format!("kept {name}\n"));
            if hard {
                fs::hard_link(&kept, &planted)
            } else {
                symlink(&kept, &planted)
            }
            .unwrap_or_else(|error| panic!("{}: {error}", planted.display()));
        }
        let step = fixture.run("pr", &[]);
        assert_eq!(step.code, Some(0), "hard={hard}: {step:?}");
        for name in LOGS {
            assert_eq!(
                read_file(&outside.join(name)),
                format!("kept {name}\n"),
                "hard={hard}: the lane wrote through the link at {name}"
            );
            match fs::symlink_metadata(fixture.evidence.join(name)) {
                Ok(entry) => assert!(
                    entry.file_type().is_file() && entry.nlink() == 1,
                    "hard={hard}: {name} is no file of the lane's own"
                ),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    assert_eq!(name, "judged.txt", "hard={hard}: the lane wrote no {name}");
                }
                Err(error) => panic!("{name}: {error}"),
            }
        }
    }
}

#[test]
fn a_fifo_left_at_a_log_name_of_the_kani_lane_is_replaced_by_a_file() {
    let fixture = BatchLane::new();
    made(&fixture.evidence);
    for name in LOGS {
        let planted = Command::new("mkfifo")
            .arg(fixture.evidence.join(name))
            .status()
            .expect("mkfifo starts");
        assert!(planted.success(), "{name}: {planted}");
    }
    let step = fixture.run("pr", &[]);
    assert_eq!(step.code, Some(0), "{step:?}");
    for name in LOGS {
        match fs::symlink_metadata(fixture.evidence.join(name)) {
            Ok(entry) => assert!(entry.file_type().is_file(), "{name} is no regular file"),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                assert_eq!(name, "judged.txt", "the lane wrote no {name}");
            }
            Err(error) => panic!("{name}: {error}"),
        }
    }
}

/// The `cargo-kani` stand-in plants the symlink on its first invocation.
#[test]
fn a_link_made_at_a_log_name_while_the_kani_lane_runs_is_not_written_through() {
    for (name, failure) in [
        ("config.txt", "the Kani judgment refused: "),
        ("list.txt", "list failed; see list.txt in the evidence"),
        ("inventory.txt", "the Kani judgment refused: "),
    ] {
        let fixture = BatchLane::new();
        let (kept, planted) = (
            fixture.lane.path("outside.txt"),
            fixture.evidence.join(name),
        );
        let done = fixture.lane.path("planted");
        written(&kept, format!("{KEPT}\n"));
        executable(
            &fixture
                .lane
                .path(&format!("home/.cache/kestrike-kani/{KANI}/bin/cargo-kani")),
            "#!/usr/bin/env bash\n\
             [ -e \"$STUB_DONE\" ] || { ln -s \"$STUB_KEPT\" \"$STUB_LINK\" && : > \"$STUB_DONE\"; }\n\
             echo 'Kani Rust Verifier 0.68.0 (cargo plugin)'\necho 'CBMC 6.11.0'\n",
        );
        let path =
            |path: &std::path::Path| path.to_str().expect("a scratch path is UTF-8").to_owned();
        let step = fixture.run(
            "pr",
            &[
                ("STUB_KEPT", &path(&kept)),
                ("STUB_LINK", &path(&planted)),
                ("STUB_DONE", &path(&done)),
            ],
        );
        assert!(exists(&done), "{name}: the stand-in made no link: {step:?}");
        assert_eq!(step.code, Some(1), "{name}: {step:?}");
        let reason = fixture.lane.read("evidence/failure.txt");
        assert!(reason.starts_with(failure), "{name}: {reason}");
        assert!(
            !exists(&fixture.evidence.join("kani-1.argv")),
            "{name}: a batch started"
        );
        assert!(
            !step.stdout.contains(KEPT) && !step.stderr.contains(KEPT),
            "{name}: the lane printed the link's target: {step:?}"
        );
        assert_eq!(
            step.stdout.contains(UNSHOWN),
            name == "list.txt",
            "{name}: {step:?}"
        );
        assert_eq!(
            read_file(&kept),
            format!("{KEPT}\n"),
            "{name}: the lane wrote through the link"
        );
    }
}

const REFUSED: &str = "the Kani judgment refused: ";

fn assert_summary_replaced(kind: Left) {
    let row = format!("{kind:?}");
    let fixture = BatchLane::new();
    let failure = assert_own_summary_replaced(&fixture.lane, &fixture.evidence, kind, &row, || {
        fixture.run_unnamed("pr", &[("STUB_FAIL", &fixture.pr[0][0])])
    });
    assert!(failure.starts_with(REFUSED), "{row}: {failure}");
}

#[test]
fn a_link_left_at_the_kani_lane_s_own_summary_keeps_its_target_s_bytes() {
    for kind in [Left::Symbolic, Left::Hard, Left::Dangling] {
        assert_summary_replaced(kind);
    }
}

/// Opening the summary FIFO for append blocks until a reader opens it.
#[test]
fn a_fifo_left_at_the_kani_lane_s_own_summary_is_replaced_by_a_file() {
    assert_summary_replaced(Left::Fifo);
}

#[test]
fn a_kani_run_that_passes_leaves_no_summary_of_an_earlier_refusal() {
    let fixture = BatchLane::new();
    let summary = fixture.evidence.join(SUMMARY);
    let step = fixture.run_unnamed("pr", &[("STUB_FAIL", &fixture.pr[0][0])]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let failure = read_file(&fixture.evidence.join("failure.txt"));
    assert!(failure.starts_with(REFUSED), "{failure}");
    assert_eq!(read_file(&summary), format!("- red: {failure}"));
    let step = fixture.run_unnamed("pr", &[]);
    assert_eq!(step.code, Some(0), "{step:?}");
    assert_eq!(
        member(&fixture.report(&step), "code"),
        &count(0),
        "{step:?}"
    );
    for name in [SUMMARY, "failure.txt"] {
        assert!(
            !exists(&fixture.evidence.join(name)),
            "{name} of the refused run stands beside the run that passed: {step:?}"
        );
    }
}

#[test]
fn a_summary_that_the_caller_names_keeps_its_lines_and_takes_the_kani_lane_s_refusal_by_append() {
    let fixture = BatchLane::new();
    let named = fixture.lane.path(SUMMARY);
    written(&named, EARLIER_LINE);
    let step = fixture.run("pr", &[("STUB_FAIL", &fixture.pr[0][0])]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let failure = read_file(&fixture.evidence.join("failure.txt"));
    assert!(failure.starts_with(REFUSED), "{failure}");
    assert_eq!(read_file(&named), format!("{EARLIER_LINE}- red: {failure}"));
    assert!(
        !exists(&fixture.evidence.join(SUMMARY)),
        "the lane wrote a summary of its own beside the one the caller named"
    );
}

/// The stand-in `cargo` links the lane's own `summary.md` to `outside.md` and exits 7, which
/// fails the provisioning child's install. The child's refusal and the lane's must leave
/// `outside.md` unchanged.
#[test]
fn a_kani_provision_that_fails_writes_through_no_link_made_at_the_lane_s_own_summary() {
    let fixture = BatchLane::new();
    let complete = fixture
        .lane
        .path(&format!("home/.cache/kestrike-kani/{KANI}/home/complete"));
    fs::remove_file(&complete).unwrap_or_else(|error| panic!("{}: {error}", complete.display()));
    executable(
        &fixture.lane.bin().join("cargo"),
        "#!/usr/bin/env bash\nln -s \"$STUB_KEPT\" \"$STUB_LINK\" && : > \"$STUB_DONE\"\nexit 7\n",
    );
    let (kept, done, summary) = (
        fixture.lane.path("outside.md"),
        fixture.lane.path("planted"),
        fixture.evidence.join(SUMMARY),
    );
    written(&kept, EARLIER_LINE);
    let path = |path: &std::path::Path| path.to_str().expect("a scratch path is UTF-8").to_owned();
    let step = fixture.run_unnamed(
        "pr",
        &[
            ("STUB_KEPT", &path(&kept)),
            ("STUB_LINK", &path(&summary)),
            ("STUB_DONE", &path(&done)),
        ],
    );
    assert_failed_provision_spared(&fixture.lane, &fixture.evidence, &kept, &done, &step);
}

const JUDGED: [&str; 3] = ["report.json", "receipt.json", "credit.json"];

#[test]
fn a_stop_ahead_of_the_kani_lane_s_function_writes_143_through_no_entry_left_at_exit_txt() {
    const EARLIER: &str = "{\"credited\": true}\n";
    for kind in Left::ALL {
        let fixture = BatchLane::new();
        let listing = fixture.evidence.join("kani-list.json");
        made(&fixture.evidence);
        written(&listing, EARLIER);
        for name in JUDGED {
            written(&fixture.evidence.join(name), EARLIER);
        }
        let command = fixture.command("pr", &[]);
        assert_stopped_in_the_lock_digest(&fixture.lane, &fixture.evidence, command, kind);
        assert_eq!(
            read_file(&listing),
            EARLIER,
            "{kind:?}: the stop arrived behind the lane function's opening removal"
        );
        for name in JUDGED {
            assert!(
                !exists(&fixture.evidence.join(name)),
                "{kind:?}: {name} of an earlier run stands beside the stop's 143"
            );
        }
    }
}

#[test]
fn a_credited_kani_run_writes_its_0_through_no_link_that_stands_at_exit_txt() {
    for (planted, code) in [(None, 0), (Some(Left::Symbolic), 1), (Some(Left::Hard), 1)] {
        let fixture = BatchLane::new();
        let (kept, exit) = (
            fixture.lane.path("outside.txt"),
            fixture.evidence.join("exit.txt"),
        );
        let aside = fixture.evidence.join("planted");
        made(&fixture.evidence);
        if let Some(left) = planted {
            left.plant(&kept, &aside, "kept\n");
        }
        let real = which("bash");
        let behind = format!(
            "#!{0}\nif [ \"$1 ${{2-}} ${{3-}}\" = \"scripts/tool.sh judge-kani judge\" ]; then\n  {0} \"$@\"; code=$?\n  \
             [ ! -e {1} ] || mv {1} {2}\n  exit \"$code\"\nfi\nexec {0} \"$@\"\n",
            real.display(),
            super::super::quoted(&aside),
            super::super::quoted(&exit),
        );
        executable(&fixture.lane.bin().join("bash"), &behind);
        let step = fixture.run("pr", &[]);
        assert_eq!(step.code, Some(code), "{planted:?}: {step:?}");
        let ended = if planted.is_some() { "kept\n" } else { "0\n" };
        assert_eq!(read_file(&exit), ended, "{planted:?}: {step:?}");
        assert_eq!(exists(&fixture.evidence.join("failure.txt")), code != 0);
    }
}

const CREDITED: &str = "### Kani pr profile: credited";

#[test]
fn a_kani_run_stopped_in_its_first_lock_digest_is_summarized_red_behind_a_credited_run() {
    let fixture = BatchLane::new();
    let passed = fixture.run("pr", &[]);
    assert_eq!(passed.code, Some(0), "{passed:?}");
    written(
        &fixture.evidence.join("credit.json"),
        "{\"refusals\": []}\n",
    );
    let earlier = fixture.summarized("pr");
    assert!(earlier.contains(CREDITED), "the run that passed: {earlier}");
    let command = fixture.command("pr", &[]);
    let (status, stdout, stderr) =
        stopped_in_the_lock_digest(&fixture.lane, command, "the stopped run");
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert_eq!(read_file(&fixture.evidence.join("exit.txt")), "143\n");
    let stopped = fixture.summarized("pr");
    assert!(
        stopped.contains("### Kani pr profile: red") && !stopped.contains(CREDITED),
        "the stopped run: {stopped}"
    );
    for name in JUDGED {
        assert!(
            !exists(&fixture.evidence.join(name)),
            "{name} of the run that passed stands beside the stop's 143"
        );
    }
}

#[test]
fn a_kani_call_with_no_profile_keeps_the_records_of_an_earlier_run() {
    const EARLIER: &str = "{\"credited\": true}\n";
    let fixture = BatchLane::new();
    made(&fixture.evidence);
    for name in JUDGED {
        written(&fixture.evidence.join(name), EARLIER);
    }
    let step = fixture.run("", &[]);
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(
        step.stderr
            .contains("usage: rust-lane.sh kani pr|scheduled"),
        "{step:?}"
    );
    for name in JUDGED {
        assert_eq!(
            read_file(&fixture.evidence.join(name)),
            EARLIER,
            "{name}: {step:?}"
        );
    }
}

#[test]
fn an_earlier_judgment_that_the_kani_lane_cannot_unlink_ends_the_run_at_its_refusal() {
    let fixture = BatchLane::new();
    let report = fixture.evidence.join("report.json");
    made(&report.join("kept"));
    let step = fixture.run("pr", &[]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let failure = fixture.lane.read("evidence/failure.txt");
    assert!(
        failure.starts_with("the lane could not unlink an earlier run's records in the evidence")
            && failure.contains("report.json"),
        "{failure}"
    );
    assert_eq!(
        (step.stdout.as_str(), step.stderr.as_str()),
        (format!("::error::{failure}").as_str(), ""),
        "{step:?}"
    );
    assert!(report.join("kept").is_dir(), "{step:?}");
    assert_eq!(fixture.ran(), Vec::<Vec<String>>::new(), "{step:?}");
}

#[test]
fn a_kani_run_reuses_its_evidence_directory_with_pathname_expansion_off() {
    assert_reused_under("noglob", &[], &[("SHELLOPTS", "noglob")], |_| Vec::new());
}

#[test]
fn a_kani_run_reuses_its_evidence_directory_with_brace_expansion_off() {
    assert_reused_under("+B", &["+B"], &[], |_| Vec::new());
}

#[test]
fn a_kani_run_reuses_its_evidence_directory_with_failglob_inherited() {
    assert_reused_under("failglob", &[], &[("BASHOPTS", "failglob")], |_| Vec::new());
}

#[test]
fn a_kani_run_reuses_its_evidence_directory_with_failglob_inherited_beside_noglob() {
    assert_reused_under(
        "failglob beside noglob",
        &[],
        &[("BASHOPTS", "failglob"), ("SHELLOPTS", "noglob")],
        |_| Vec::new(),
    );
}

fn utf8(path: &std::path::Path) -> String {
    path.to_str().expect("a scratch path is UTF-8").to_owned()
}

/// Bash reads the file `BASH_ENV` names before the script. With `GLOBIGNORE` set to `*`, Bash
/// drops every match of a pathname pattern.
#[test]
fn a_kani_run_reuses_its_evidence_directory_with_globignore_set_by_its_startup_file() {
    assert_reused_under("GLOBIGNORE", &[], &[], |fixture| {
        let startup = fixture.lane.path("startup.sh");
        written(&startup, "GLOBIGNORE='*'\n");
        vec![("BASH_ENV", utf8(&startup))]
    });
}

#[test]
fn a_globignore_the_script_cannot_unset_ends_the_lane_ahead_of_its_evidence() {
    let fixture = BatchLane::new();
    let startup = fixture.lane.path("startup.sh");
    written(&startup, "readonly GLOBIGNORE='*'\n");
    let step = fixture.run("pr", &[("BASH_ENV", &utf8(&startup))]);
    assert_eq!(step.code, Some(2), "{step:?}");
    assert!(
        step.stderr.ends_with(
            "rust-lane.sh: GLOBIGNORE does not unset, so a pathname pattern of the lane would \
             skip the names it matches\n"
        ),
        "{step:?}"
    );
    assert!(!exists(&fixture.evidence), "the lane made its evidence");
}

#[test]
fn a_kani_run_reuses_its_evidence_directory_behind_an_rm_on_path_that_removes_nothing() {
    let fixture = assert_reused_under("an rm on PATH", &[], &[], |fixture| {
        let (name, log) = inert_rm(&fixture.lane);
        vec![(name, utf8(std::path::Path::new(&log)))]
    });
    assert_evidence_unlinked_by_the_standard_rm(&fixture.lane, &fixture.evidence);
}

/// Under `nocaseglob` the pattern `kani-*.txt` matches `KANI-9.TXT`.
#[test]
fn a_kani_run_with_nocaseglob_inherited_keeps_the_files_whose_names_differ_in_case() {
    const VARIANTS: [&str; 4] = ["KANI-9.ARGV", "KANI-9.TXT", "KANI-9.EXIT", "KANI-9.END"];
    let fixture = BatchLane::new();
    made(&fixture.evidence);
    for name in VARIANTS {
        written(&fixture.evidence.join(name), "kept\n");
    }
    let step = fixture.run("pr", &[("BASHOPTS", "nocaseglob")]);
    assert_eq!(step.code, Some(0), "{step:?}");
    assert_eq!(&fixture.ran(), &fixture.pr, "{step:?}");
    let kept: Vec<&str> = VARIANTS
        .into_iter()
        .filter(|name| {
            fs::read_to_string(fixture.evidence.join(name))
                .ok()
                .as_deref()
                == Some("kept\n")
        })
        .collect();
    assert_eq!(
        kept, VARIANTS,
        "the lane removed a file its pattern does not name"
    );
}

#[test]
fn a_stop_keeps_a_link_at_exit_txt_that_it_cannot_unlink_and_writes_no_143() {
    for kind in [Left::Symbolic, Left::Hard, Left::Dangling] {
        let fixture = BatchLane::new();
        let command = fixture.command("pr", &[]);
        assert_stop_keeps_an_entry_it_cannot_unlink(
            &fixture.lane,
            &fixture.evidence,
            command,
            kind,
        );
    }
}

/// With `noclobber`, Bash waits for a reader when opening a FIFO for writing.
#[test]
fn a_stop_keeps_a_fifo_at_exit_txt_that_it_cannot_unlink_and_ends_without_a_write() {
    let fixture = BatchLane::new();
    let command = fixture.command("pr", &[]);
    assert_stop_keeps_an_entry_it_cannot_unlink(
        &fixture.lane,
        &fixture.evidence,
        command,
        Left::Fifo,
    );
}

#[test]
fn a_stop_that_cannot_unlink_a_fifo_at_exit_txt_sends_its_reader_no_byte() {
    let fixture = BatchLane::new();
    let command = fixture.command("pr", &[]);
    assert_stop_sends_no_byte_to_a_fifo_it_cannot_unlink(&fixture.lane, &fixture.evidence, command);
}

#[test]
fn a_stop_that_cannot_create_exit_txt_stops_the_lane_s_command_and_exits_143() {
    let fixture = BatchLane::new();
    let mut command = fixture.command("pr", &[("STUB_HANG", &fixture.pr[0][0])]);
    defaulted(&mut command, &[libc::SIGTERM]);
    bound_by_the_mode(&mut command);
    let child = fixture.lane.start(command);
    wait_for_batch(&fixture, &child);
    let exit = fixture.evidence.join("exit.txt");
    assert!(!exists(&exit), "an exit record stands ahead of the stop");
    {
        let _held = Unwritable::new(&fixture.evidence);
        signal(child.pid(), libc::SIGTERM);
        let begun = Instant::now();
        while !child.ended() {
            assert!(
                begun.elapsed() < HANG,
                "the lane did not stop within {HANG:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    no_survivors(&fixture);
    let (status, stdout, stderr) = child.wait(HANG);
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    let log = read_file(&fixture.evidence.join("kani-1.txt"));
    assert!(
        log.contains(
            "rust-lane.sh: the lane could not create exit.txt in the evidence and wrote no 143 \
             there: "
        ),
        "the batch's log, which is the handler's standard error: {log}"
    );
    assert!(!exists(&exit), "an entry stands at exit.txt");
}

#[test]
fn a_stop_with_no_rm_on_path_replaces_a_link_at_exit_txt_with_its_143() {
    let fixture = BatchLane::new();
    let mut command = fixture.command("pr", &[]);
    command.env("PATH", path_without_rm(&fixture.lane));
    assert_stopped_in_the_lock_digest(&fixture.lane, &fixture.evidence, command, Left::Symbolic);
}

#[test]
fn a_stop_behind_an_rm_on_path_that_removes_nothing_replaces_a_link_at_exit_txt_with_its_143() {
    let fixture = BatchLane::new();
    let mut command = fixture.command("pr", &[]);
    let (name, log) = inert_rm(&fixture.lane);
    command.env(name, log);
    assert_stopped_in_the_lock_digest(&fixture.lane, &fixture.evidence, command, Left::Symbolic);
    assert_evidence_unlinked_by_the_standard_rm(&fixture.lane, &fixture.evidence);
}

/// If `exit.txt` names a directory, the handler's `rm -f` fails.
#[test]
fn a_stop_with_standard_error_closed_exits_143_and_writes_no_failure_txt() {
    let fixture = BatchLane::new();
    made(&fixture.evidence);
    let exit = fixture.evidence.join("exit.txt");
    made(&exit);
    let mut command = fixture.command("pr", &[]);
    unheard(&mut command);
    let (status, stdout, stderr) =
        stopped_in_the_lock_digest(&fixture.lane, command, "a closed standard error");
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert!(
        !exists(&fixture.evidence.join("failure.txt")),
        "the stop wrote failure.txt"
    );
    assert!(exit.is_dir(), "the directory at exit.txt is gone");
}

#[test]
fn a_stop_during_the_provision_writes_143_through_no_link_at_exit_txt_it_cannot_unlink() {
    let fixture = BatchLane::new();
    let complete = fixture
        .lane
        .path(&format!("home/.cache/kestrike-kani/{KANI}/home/complete"));
    fs::remove_file(&complete).unwrap_or_else(|error| panic!("{}: {error}", complete.display()));
    executable(
        &fixture.lane.bin().join("cargo"),
        "#!/usr/bin/env bash\necho \"$$\" >> \"$STUB_PIDS\"\nexec sleep 600\n",
    );
    let mut command = fixture.command("pr", &[]);
    defaulted(&mut command, &[libc::SIGTERM]);
    bound_by_the_mode(&mut command);
    let child = fixture.lane.start(command);
    wait_for_batch(&fixture, &child);
    let (kept, exit) = (
        fixture.lane.path("outside.txt"),
        fixture.evidence.join("exit.txt"),
    );
    Left::Symbolic.plant(&kept, &exit, "0\n");
    {
        let _held = Unwritable::new(&fixture.evidence);
        signal(child.pid(), libc::SIGTERM);
        let begun = Instant::now();
        while !child.ended() {
            assert!(
                begun.elapsed() < HANG,
                "the lane did not stop within {HANG:?}"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    no_survivors(&fixture);
    let (status, stdout, stderr) = child.wait(HANG);
    assert_eq!(status.code(), Some(143), "{stdout}{stderr}");
    assert_eq!(
        read_file(&kept),
        "0\n",
        "a stop wrote through the link at exit.txt: {stdout}{stderr}"
    );
    assert_eq!(
        fs::read_link(&exit).ok(),
        Some(kept),
        "another entry stands at exit.txt"
    );
}

/// With the supplied shell options, the second run must leave only its own batch files and
/// preserve the log symlink targets.
fn assert_reused_under(
    option: &str,
    options: &[&str],
    set: &[(&str, &str)],
    arrange: impl Fn(&BatchLane) -> Vec<(&'static str, String)>,
) -> BatchLane {
    let fixture = BatchLane::new();
    let arranged = arrange(&fixture);
    let mut set = set.to_vec();
    set.extend(arranged.iter().map(|(name, value)| (*name, value.as_str())));
    let planned = fixture.pr.clone();
    let planned = &planned;
    assert!(planned.len() > 1, "the pr profile plans two batches");
    let outside = fixture.lane.path("outside");
    made(&outside);
    let beyond = planned
        .len()
        .checked_add(1)
        .expect("the extended batch count fits");
    let unfinished = fixture.evidence.join(format!("{RECORD}.tmp"));
    for run in ["first", "second"] {
        let row = format!("{option}, the {run} run");
        let step = fixture.run_from(options, "pr", &set, &[]);
        assert_eq!(step.code, Some(0), "{row}: {step:?}");
        assert_eq!(&fixture.ran(), planned, "{row}: {step:?}");
        assert_eq!(
            member(&fixture.report(&step), "code"),
            &count(0),
            "{row}: {step:?}"
        );
        assert_eq!(
            listed_batches(&fixture),
            expected_files(planned.len(), 1..=planned.len()),
            "{row}: a batch file of another run stands beside this run's"
        );
        assert!(
            !exists(&unfinished),
            "{row}: an earlier run record's temporary file stands beside this run's record"
        );
        for name in LOGS {
            let (kept, log) = (outside.join(name), fixture.evidence.join(name));
            if name != "judged.txt" {
                assert_own_file(&log, &row);
            }
            if run == "first" {
                if name != "judged.txt" {
                    fs::remove_file(&log).unwrap_or_else(|error| panic!("{row}: {name}: {error}"));
                }
                Left::Symbolic.plant(&kept, &log, &format!("{KEPT}\n"));
            } else {
                assert_eq!(
                    read_file(&kept),
                    format!("{KEPT}\n"),
                    "{row}: the lane wrote through the link left at {name}"
                );
            }
        }
        if run == "first" {
            for name in expected_files(1, 1..=1)
                .into_iter()
                .chain(expected_files(beyond, beyond..=beyond))
            {
                written(&fixture.evidence.join(name), "0\n");
            }
            written(&unfinished, "{}\n");
        }
    }
    fixture
}
