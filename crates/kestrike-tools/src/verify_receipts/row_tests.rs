//! The row command's unit cases: the name under which a lane's run reports the target a judge
//! names, and the arms' list.

use super::super::checker::QUINT;
use super::super::pointer::WORKSPACE;
use super::{ARMS, reported};
use crate::json::{self, Value};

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

/// A judge's target is asked under the name the lane's run gives its test executable: the
/// package's name with `_` for each `-` for `lib`, and the target's name, spelled alike, for
/// another target, where the inventory lists that name for the judge's package and for no
/// other.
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
        let named = reported(&inventory, package, target);
        let named = named.map_err(|refused| refused.reason().to_string());
        assert_eq!(named.as_deref(), Ok(own), "{package} {target}");
    }
}

/// An unknown mapping is refused: a package the inventory's section lacks, a target it does
/// not list for the package, one it lists for another package alone, and one it lists by
/// another spelling. An ambiguous one is refused: a name that two packages list, and a target
/// named by the library's own name, which a run does not tell from the library. Each refusal
/// names the judge's package and target.
#[test]
fn an_unknown_or_ambiguous_target_is_refused() {
    let inventory = inventory();
    for (package, target, why) in [
        (
            "unlisted",
            "lib",
            "lists no target unlisted for the package unlisted",
        ),
        (
            "replay",
            "none_it",
            "lists no target none_it for the package replay",
        ),
        (
            "replay",
            "other",
            "lists no target other for the package replay",
        ),
        (
            "replay-aws",
            "owner-cli",
            "lists no target owner_cli for the package replay-aws",
        ),
        (
            "replay",
            "shared_it",
            "lists a target shared_it for 2 packages",
        ),
        (
            "other",
            "shared_it",
            "lists a target shared_it for 2 packages",
        ),
        (
            "replay",
            "replay",
            "a run tells no target of the library's own name from the library",
        ),
        (
            "replay-aws",
            "replay-aws",
            "a run tells no target of the library's own name",
        ),
    ] {
        let refused = reported(&inventory, package, target).expect_err("no one target");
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
        let refused = reported(inventory, "replay", "lib").expect_err("no listing");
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
