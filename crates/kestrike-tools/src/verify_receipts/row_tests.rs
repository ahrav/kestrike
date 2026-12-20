//! The row command's unit cases: the inventory's hold on the name under which a lane's run
//! reports the target a judge names, the refusal of a commit that lists an entry the
//! comparison does not read, the arms' list and the files each arm declares.

use std::fs;

use super::super::checker::{Checker, QUINT};
use super::super::pointer::WORKSPACE;
use super::{ARMS, commit, reported};
use crate::json::{self, Value};
use crate::measurement_frame::tracked_tree::{self, environ, git, repository};

/// An inventory of three packages: one with a library, a binary and an integration test, one
/// whose name holds a `-`, and one that lists an integration test of the first one's name.
fn inventory() -> Value {
    json::parse(
        r#"{"ordinary": {
            "replay": {"targets": ["replay", "replay_tool", "replay_it", "shared_it"]},
            "replay-aws": {"targets": ["replay_aws", "doc:replay_aws", "owner-cli"]},
            "other": {"targets": ["other", "shared_it"]}
        }, "asan": {"unlisted": {"targets": ["unlisted"]}}}"#,
    )
    .expect("the inventory is JSON")
}

/// A judge's target is asked under the name the lane's run gives its test executable, as the
/// arm's plan reads it of the judged commit, where the inventory lists that name for the
/// judge's package and for no other.
#[test]
fn a_judge_s_target_is_the_one_the_inventory_lists_for_its_package_alone() {
    let inventory = inventory();
    for (package, target, own) in [
        ("replay", "lib", "replay"),
        ("replay", "replay_it", "replay_it"),
        ("replay", "replay-tool", "replay_tool"),
        ("replay-aws", "lib", "replay_aws"),
        ("other", "lib", "other"),
    ] {
        let held = reported(&inventory, package, target, own);
        let held = held.map_err(|refused| refused.reason().to_string());
        assert_eq!(held, Ok(()), "{package} {target}");
    }
}

/// An unknown mapping is refused: a package the inventory's section lacks, a target it does
/// not list for the package, one it lists for another package alone, and one it lists by
/// another spelling. An ambiguous one is refused: a name that two packages list. Each refusal
/// names the judge's package and target.
#[test]
fn an_unknown_or_ambiguous_target_is_refused() {
    let inventory = inventory();
    for (package, target, own, why) in [
        (
            "unlisted",
            "lib",
            "unlisted",
            "lists no target unlisted for the package unlisted",
        ),
        (
            "replay",
            "none_it",
            "none_it",
            "lists no target none_it for the package replay",
        ),
        (
            "replay",
            "other",
            "other",
            "lists no target other for the package replay",
        ),
        (
            "replay-aws",
            "owner-cli",
            "owner_cli",
            "lists no target owner_cli for the package replay-aws",
        ),
        (
            "replay",
            "shared_it",
            "shared_it",
            "lists a target shared_it for 2 packages",
        ),
        (
            "other",
            "shared_it",
            "shared_it",
            "lists a target shared_it for 2 packages",
        ),
    ] {
        let refused = reported(&inventory, package, target, own).expect_err("no one target");
        let reason = refused.reason().to_string();
        let names =
            format!("the lane's run names no one target for the judge's {package} {target}: ");
        assert!(
            reason.starts_with(&names) && reason.contains(why),
            "{reason}"
        );
    }
    let formless = json::parse(r#"{"ordinary": ["replay"]}"#).expect("JSON");
    for inventory in [&formless, &Value::Null] {
        let refused = reported(inventory, "replay", "lib", "replay").expect_err("no listing");
        let reason = refused.reason().to_string();
        assert!(
            reason.contains("lists no target replay for the package replay"),
            "{reason}"
        );
    }
}

/// Each lane whose records a row links through the pointer rule has one arm, so a row of the
/// lane is judged by that lane's own judge and by no other. A job of another lane has none,
/// and the command refuses it with no fallback judge.
#[test]
fn each_lane_a_row_links_has_one_arm_and_a_job_of_another_lane_has_none() {
    for (job, arms) in [(WORKSPACE, 1), (QUINT, 1), ("loom", 0), ("", 0)] {
        let serving = ARMS.iter().filter(|arm| arm.jobs().contains(&job));
        assert_eq!(serving.count(), arms, "the arms of the job {job:?}");
    }
}

/// Beside the command's six declared inputs, an arm names the files of the judged commit that
/// its lane's judge reads by their paths in the checkout, and the command holds each to that
/// commit as it holds the six. The Quint arm names its lane's declaration of pins and blocked
/// cases, under the path by which the lane's checker reads it, so no other file stands for
/// the one the judge reads. The workspace arm names none: a row of the workspace lane is held
/// to the six alone, at a commit that holds no file of the Quint lane as at any other.
#[test]
fn the_quint_arm_declares_its_lane_s_pins_and_the_workspace_arm_no_file() {
    let declared = |job: &str| {
        let arm = ARMS.iter().find(|arm| arm.jobs().contains(&job));
        arm.expect("the job has an arm").declared()
    };
    assert_eq!(declared(QUINT), ["verification/quint/expected.json"]);
    let checker = Checker::of(QUINT).expect("the Quint lane has a checker");
    assert_eq!(
        declared(QUINT),
        [checker.declaration()],
        "the path under which the lane's checker reads its declaration"
    );
    assert!(
        declared(WORKSPACE).is_empty(),
        "the workspace arm declares {:?}",
        declared(WORKSPACE)
    );
}

/// A commit that lists a submodule's entry is one the command compares nothing of at that
/// name: the entry's files stand in a repository of their own, and Git's status of the
/// checkout shows no change there. The checkout is refused by the entry's name, as one whose
/// entry the command has not compared and in no words of a file that differs; the commit
/// ahead of the entry is the checkout's.
#[test]
fn a_commit_that_lists_a_submodule_s_entry_is_refused_as_not_compared() {
    let scratch = repository("row-commit-submodule", &[("plain.txt", b"text\n")]);
    let (top, environ) = (scratch.0.as_path(), environ());
    let judged = || commit(top, &environ).map_err(|refused| refused.reason().to_string());
    let plain = tracked_tree::commit(top, "a file");
    assert_eq!(judged(), Ok(plain.clone()));

    fs::create_dir(top.join("sub")).expect("the submodule's directory is made");
    let entry = format!("160000,{plain},sub");
    git(top, &["update-index", "--add", "--cacheinfo", &entry]);
    let listed = tracked_tree::commit(top, "a submodule's entry");
    let entries = git(top, &["ls-tree", &listed, "sub"]).stdout;
    assert!(entries.starts_with(b"160000 commit "), "{entries:?}");
    assert_eq!(
        judged(),
        Err("the commit lists \"sub\", which is a submodule's entry, whose files no comparison reads: the command has not compared the entry with the checkout, so the checkout's files are not known to be the commit's".to_owned())
    );
}
