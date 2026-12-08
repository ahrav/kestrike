use std::os::unix::fs::symlink;

use crate::chaos_contract::{Arguments, Checker, claim};
use crate::json::{self, Object, Text, Value};
use crate::paths::tests::Scratch;

fn object(source: &str) -> Object {
    let Value::Object(object) = json::parse(source).expect("JSON") else {
        panic!("an object");
    };
    object
}

fn rooted(root: &std::path::Path) -> Checker {
    let args = Arguments {
        root: Some(Text::from(root.to_str().expect("a UTF-8 path"))),
        ..Arguments::default()
    };
    Checker::new(Object::new(), args)
}

#[test]
fn claim_refuses_a_ledger_that_lacks_a_member_it_prints() {
    let ledger = r#"{"system": "s", "scenarios": [], "invariants": [], "fences": []}"#;
    let project = Text::from("trusted_base:\n  - the judge\n");
    let rendered = claim(&project, &object(ledger), &[]).expect("a claim");
    assert!(
        rendered
            .to_string()
            .ends_with("## Trusted base\n\n- the judge\n")
    );
    let lacking = r#"{"system": "s", "scenarios": [], "invariants": []}"#;
    let refused = claim(&project, &object(lacking), &[]).expect_err("no fences");
    assert_eq!(
        refused.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: KeyError: 'fences'"
    );
}

#[test]
fn relative_ends_the_check_for_a_root_in_a_link_loop() {
    let scratch = Scratch::new("chaos-contract-project");
    let inside = scratch.0.join("chaos").join("project.yaml");
    std::fs::create_dir_all(inside.parent().expect("a parent")).expect("a directory");
    std::fs::write(&inside, "").expect("a file");
    let path = Text::from(inside.to_str().expect("a UTF-8 path"));
    let found = rooted(&scratch.0).relative(&path).expect("a relative path");
    assert_eq!(found.to_string(), "chaos/project.yaml");
    symlink("b", scratch.0.join("a")).expect("a link");
    symlink("a", scratch.0.join("b")).expect("a link");
    let refused = rooted(&scratch.0.join("a"))
        .relative(&path)
        .expect_err("a loop");
    assert!(
        refused.line().to_string().starts_with(
            "validate_contract: the check itself failed and decided nothing: RuntimeError: "
        ),
        "{}",
        refused.line()
    );
}
