use serde_json::json;

use super::*;
use crate::phase::tests::fresh;

#[test]
fn a_receipt_outside_the_root_is_published_once_beside_its_evidence() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let file = scratch.path().join("receipt.json");
    let target = target(&root, &file).expect("a new receipt outside the root");
    assert_eq!(
        target.evidence(),
        scratch
            .path()
            .canonicalize()
            .expect("the scratch directory")
            .join("receipt.json.evidence")
    );
    reserve(&target).expect("the evidence directory");
    assert!(
        reserve(&target).is_err(),
        "the evidence directory is made once"
    );
    publish(&target, &json!({"key": 1})).expect("the receipt");
    assert_eq!(
        fs::read_to_string(&file).expect("the receipt"),
        "{\n  \"key\": 1\n}\n"
    );
    let detail = publish(&target, &json!({"key": 2}))
        .expect_err("a second publish")
        .detail;
    assert!(detail.contains("File exists"), "{detail}");
    assert_eq!(
        fs::read_to_string(&file).expect("the receipt"),
        "{\n  \"key\": 1\n}\n"
    );
    let staged: Vec<_> = fs::read_dir(scratch.path())
        .expect("the directory")
        .collect();
    assert_eq!(
        staged.len(),
        3,
        "the root, the receipt and its evidence alone stand"
    );
}

#[test]
fn a_receipt_that_exists_lies_in_the_root_or_names_no_file_is_refused() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir_all(root.join("verification")).expect("a root");
    let taken = scratch.path().join("taken.json");
    fs::write(&taken, "{}").expect("a taken receipt");
    let cases = [
        (taken, "taken.json exists"),
        (root.join("verification/receipt.json"), "lies in the root"),
        (root.join("receipt.json"), "lies in the root"),
        (
            scratch.path().join("absent/receipt.json"),
            "the receipt's directory",
        ),
        (scratch.path().join("dir/"), "names no file"),
    ];
    for (file, reason) in cases {
        let detail = target(&root, &file)
            .err()
            .map(|verdict| verdict.detail)
            .unwrap_or_default();
        assert!(detail.contains(reason), "{}: {detail}", file.display());
    }
    let alias = root.join("verification/..");
    let detail = target(&alias, &root.join("aliased.json"))
        .err()
        .map(|verdict| verdict.detail)
        .unwrap_or_default();
    assert!(detail.contains("lies in the root"), "alias: {detail}");
    let linked = scratch.path().join("linked-root");
    std::os::unix::fs::symlink(&root, &linked).expect("a link to the root");
    let detail = target(&linked, &root.join("linked.json"))
        .err()
        .map(|verdict| verdict.detail)
        .unwrap_or_default();
    assert!(detail.contains("lies in the root"), "link: {detail}");
    let detail = target(
        &scratch.path().join("absent-root"),
        &scratch.path().join("r.json"),
    )
    .err()
    .map(|verdict| verdict.detail)
    .unwrap_or_default();
    assert!(detail.contains("the root"), "absent root: {detail}");
    for name in ["new/.", "new/..", "."] {
        let detail = target(&root, &scratch.path().join(name))
            .err()
            .map(|verdict| verdict.detail)
            .unwrap_or_default();
        assert!(detail.contains("names no file"), "{name}: {detail}");
    }
}

#[test]
fn the_evidence_directory_is_private_and_a_replay_publishes_without_one() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let live = target(&root, &scratch.path().join("live.json")).expect("a target");
    reserve(&live).expect("the evidence directory");
    let mode = fs::metadata(live.evidence())
        .expect("its metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    publish(&live, &json!({"key": 1})).expect("a live receipt");
    let replay = target(&root, &scratch.path().join("replay.json")).expect("a target");
    publish(&replay, &json!({"key": 2})).expect("a replay's receipt");
    assert!(!replay.evidence().exists());
    assert_eq!(
        fs::read_to_string(scratch.path().join("replay.json")).expect("the receipt"),
        "{\n  \"key\": 2\n}\n"
    );
}

#[test]
fn a_receipt_is_published_beside_stale_or_long_names() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let file = scratch.path().join("receipt.json");
    let stale = format!("receipt.json.{}.staged", std::process::id());
    fs::write(scratch.path().join(stale), "stale").expect("a stale staged file");
    let stood = target(&root, &file).expect("a target");
    publish(&stood, &json!({"key": 1})).expect("a receipt beside a stale name");
    let long = scratch.path().join(format!("{}.json", "r".repeat(250)));
    let stood = target(&root, &long).expect("a target");
    publish(&stood, &json!({"key": 1})).expect("a receipt of a long name");
    assert!(long.is_file());
}

#[test]
fn a_directory_the_receipt_cannot_sync_leaves_no_receipt() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: `geteuid` reads the process's effective user id.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    let shut = scratch.path().join("shut");
    fs::create_dir(&shut).expect("a directory");
    let file = shut.join("receipt.json");
    let stood = target(&root, &file).expect("a target");
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o300)).expect("write and search");
    let published = publish(&stood, &json!({"key": 1}));
    fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).expect("the mode again");
    assert!(published.is_err());
    assert!(!file.exists(), "no receipt stands");
    assert_eq!(fs::read_dir(&shut).expect("the directory").count(), 0);
}
