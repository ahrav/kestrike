//! The run's behaviors that stand as kept defects, each pinned as the run gives it, and the fixture's
//! own writes into a clone that tracks links.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use kestrike_tools::json::{self, Value};
use kestrike_tools::orderings::check::{CATALOG, GENMC};

use super::fixture::*;

/// The fixture replaces the lane script and the catalog of a clone that tracks a link at each by a new
/// regular file renamed over the link, so each link's target keeps its bytes.
#[test]
fn the_fixture_replaces_a_tracked_link_and_its_target_keeps_its_bytes() {
    let outside = super::Scratch::new("kept-outside");
    let (lane, catalog) = (outside.0.join("lane"), outside.0.join("catalog"));
    let outside_lane = b"#!/bin/sh\nexit 0\n".to_vec();
    let outside_catalog = fs::read(super::top().join(CATALOG)).expect("reads");
    fs::write(&lane, &outside_lane).expect("written");
    fs::write(&catalog, &outside_catalog).expect("written");
    let fixture = Fixture::prepared("kept-links", |repo| {
        for (name, target) in [("scripts/rust-lane.sh", &lane), (CATALOG, &catalog)] {
            link_entry(repo, name, target);
        }
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "links"]);
    });
    fixture.commit();
    assert_eq!(fs::read(&lane).expect("reads"), outside_lane);
    assert_eq!(fs::read(&catalog).expect("reads"), outside_catalog);
    for name in ["scripts/rust-lane.sh", CATALOG] {
        let status = fs::symlink_metadata(fixture.repo.join(name)).expect("stats");
        assert!(status.is_file(), "{name} is a regular file");
    }
}

/// The fixture refuses a clone whose tracked directory is a link out of the clone before it writes there:
/// the lane script's replacement under a linked `scripts` fails the fixture, and the file the link reaches
/// keeps its bytes and its mode.
#[test]
fn the_fixture_refuses_a_linked_parent_before_any_write_outside_the_clone() {
    let outside = super::Scratch::new("kept-outside-parent");
    let moved = outside.0.join("scripts");
    let lane = moved.join("rust-lane.sh");
    let mut before = None;
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Fixture::prepared("kept-linked-parent", |repo| {
            fs::rename(repo.join("scripts"), &moved).expect("moved out");
            symlink(&moved, repo.join("scripts")).expect("linked");
            let status = fs::metadata(&lane).expect("stats");
            before = Some((fs::read(&lane).expect("reads"), status.permissions().mode()));
        })
    }));
    assert!(made.is_err(), "the fixture refuses the linked parent");
    let status = fs::metadata(&lane).expect("stats");
    assert_eq!(
        Some((fs::read(&lane).expect("reads"), status.permissions().mode())),
        before
    );
    let names: Vec<String> = fs::read_dir(&moved)
        .expect("lists")
        .map(|entry| {
            entry
                .expect("lists")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with('.'))
        .collect();
    assert_eq!(
        names,
        Vec::<String>::new(),
        "no staging file outside the clone"
    );
}

#[test]
fn a_case_s_link_fails_at_a_tracked_directory_link_and_the_file_it_reaches_stays() {
    let outside = super::Scratch::new("kept-outside-tracked");
    let moved = outside.0.join("scripts");
    let lane = moved.join("rust-lane.sh");
    let elsewhere = outside.0.join("elsewhere");
    fs::write(&elsewhere, "#!/bin/sh\nexit 0\n").expect("written");
    let mut observed = None;
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Fixture::prepared("kept-tracked-parent", |repo| {
            fs::rename(repo.join("scripts"), &moved).expect("moved out");
            symlink(&moved, repo.join("scripts")).expect("linked");
            git(repo, &["add", "-A"]);
            git(repo, &["commit", "-qm", "a linked scripts directory"]);
            assert!(
                git(repo, &["ls-tree", "HEAD", "--", "scripts"]).starts_with("120000 "),
                "HEAD tracks scripts as a link"
            );
            let status = fs::symlink_metadata(&lane).expect("stats");
            assert!(status.is_file());
            let before = (fs::read(&lane).expect("reads"), status.permissions().mode());
            let refused = std::panic::catch_unwind(|| {
                link_entry(repo, "scripts/rust-lane.sh", &elsewhere);
            });
            let refusal = refused
                .err()
                .and_then(|refused| refused.downcast_ref::<String>().cloned());
            let wanted = format!("{} is no directory", repo.join("scripts").display());
            observed = Some((refusal, wanted, before));
        })
    }));
    assert!(built.is_err(), "the fixture refuses the linked parent too");
    let (refusal, wanted, before) = observed.expect("the prepare step reached the link");
    assert_eq!(refusal, Some(wanted), "the link fails at the linked parent");
    let status = fs::symlink_metadata(&lane).expect("stats");
    assert!(status.is_file(), "the lane script stays a regular file");
    assert_eq!(
        (fs::read(&lane).expect("reads"), status.permissions().mode()),
        before
    );
}

/// A declared GenMC case whose name holds path parts reaches the lane's command line as the declaration
/// spells it: the run derives the lane's arguments and the case's evidence names from it, and the lane
/// stand-in records the arguments and writes nothing for such a case.
#[test]
fn a_genmc_case_name_with_path_parts_reaches_the_lane_as_declared() {
    let fixture = Fixture::new("kept-case-name");
    let declaration = fixture.repo.join(GENMC);
    let mut declared = read_json(&declaration);
    let case = get(get(&declared, "cases"), "join-production").clone();
    let Value::Object(object) = &mut declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(cases)) = object.get_mut("cases") else {
        panic!("the declaration holds cases");
    };
    cases.insert("join/../../zq-outside", case);
    replace_entry(&fixture.repo, GENMC, json::line(&declared).as_bytes());
    fixture.commit_with(|catalog| {
        needing(
            catalog,
            JOIN_ROW,
            vec![entry("genmc", &["join/../../zq-outside"], JOIN_FREED)],
        );
    });
    let ran = fixture.run_rows(&[JOIN_ROW]);
    assert_eq!(
        ran.code(),
        Some(3),
        "the baseline case has no verdict: {}",
        ran.stderr
    );
    let calls = fixture.lines(".lane");
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].ends_with(" genmc scheduled join/../../zq-outside"),
        "{calls:?}"
    );
    let mut escaped = Vec::new();
    let mut pending = vec![fixture.base.clone()];
    while let Some(at) = pending.pop() {
        for listed in fs::read_dir(&at).expect("lists") {
            let listed = listed.expect("lists");
            if listed.file_name().to_string_lossy().contains("zq-outside") {
                escaped.push(listed.path());
            }
            if listed.file_type().expect("a type").is_dir() {
                pending.push(listed.path());
            }
        }
    }
    assert_eq!(
        escaped,
        Vec::<std::path::PathBuf>::new(),
        "no entry anywhere under the fixture"
    );
}

/// A tracked `.gitattributes` that marks a file `export-ignore` leaves that file out of the copy, which
/// `git archive` makes, while the report names the revision that holds it.
#[test]
fn an_export_ignore_attribute_leaves_a_tracked_file_out_of_the_copy() {
    let fixture = Fixture::new("kept-attributes");
    replace_entry(
        &fixture.repo,
        ".gitattributes",
        b"SECURITY.md export-ignore\n",
    );
    let revision = fixture.commit();
    let ran = fixture.run_rows(&[RUN_FENCE]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    assert_eq!(string(get(ran.report(), "revision")), revision);
    assert!(fixture.repo.join("SECURITY.md").is_file());
    assert!(!fixture.resolved("work/copy/SECURITY.md").exists());
}

/// An existing empty work directory that every user may write is taken as the run's scratch.
#[test]
fn an_empty_work_directory_others_may_write_is_taken() {
    let fixture = Fixture::new("kept-shared-work");
    fixture.commit();
    let work = fixture.base.join("shared");
    fs::create_dir(&work).expect("made");
    fs::set_permissions(&work, fs::Permissions::from_mode(0o777)).expect("moded");
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            work: Some(work.clone()),
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    assert_eq!(
        fs::metadata(&work).expect("stats").permissions().mode() & 0o777,
        0o777
    );
}

/// A committed catalog that is a link to a file outside the checkout is read through the link, by name and
/// whole, by the copy's check and the run.
#[test]
fn a_catalog_committed_as_a_link_is_read_through_it() {
    let fixture = Fixture::new("kept-catalog-link");
    fixture.commit();
    let outside = fixture.base.join("catalog.json");
    fs::copy(fixture.repo.join(CATALOG), &outside).expect("copied");
    link_entry(&fixture.repo, CATALOG, &outside);
    git(&fixture.repo, &["add", "-A"]);
    git(&fixture.repo, &["commit", "-qm", "a linked catalog"]);
    let ran = fixture.run_rows(&[RUN_FENCE]);
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    let copied = fixture.resolved("work/copy").join(CATALOG);
    assert!(
        fs::symlink_metadata(&copied)
            .expect("stats")
            .file_type()
            .is_symlink()
    );
    assert_eq!(results(ran.report(), RUN_FENCE), ["survived"; 2]);
}

/// A loom test's output is read and digested whole: a planted output of 16 MiB stands in the evidence
/// with the digest of all its bytes.
#[test]
fn a_loom_output_is_read_and_digested_whole() {
    let fixture = Fixture::new("kept-big-output");
    fixture.commit();
    let tests = run_tests();
    let ran = fixture.run_with(
        &[RUN_FENCE],
        Opts {
            plan: Some(plan(&[(&tests[0], &[("planted", "big")])])),
            ..Opts::default()
        },
    );
    assert_eq!(ran.code(), Some(0), "{}", ran.stderr);
    let entry = &row_results(ran.report(), RUN_FENCE)[0];
    let output = string(get(entry, "output"));
    assert!(fs::metadata(&output).expect("stats").len() > 16 << 20);
    assert_eq!(string(get(entry, "digest")), sha256_of(Path::new(&output)));
}
