//! The row command's unit cases: the name under which a lane's run reports the target a judge
//! names, and the refusal of a commit that lists an entry the comparison does not read.

use std::fs;

use super::{commit, reported};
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
