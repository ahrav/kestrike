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
        scratch.path().join("receipt.json.evidence")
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
}
