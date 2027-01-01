use std::fs;
use std::path::Path;

use super::counts;
use crate::genmc::refusal::Error;
use crate::kani::{EXPECTED, INVENTORY, VERUS};
use crate::paths::tests::Scratch;

/// A declaration of three harnesses that holds a count for two of them and lists the third nowhere else.
const DECLARATION: &str = r#"{"kani": "0.68.0", "package": "kestrike",
 "cbmc": ["--max-field-sensitivity-array-size", "128"], "batch_budget": {"pr": 2, "scheduled": 2},
 "sources": [], "singles": {"m::a": 1, "m::b": 1, "m::new": 2}, "families": {},
 "checks": {"m::a": 9, "m::b": 9}, "compared": ["m::a", "m::b"], "argument_only": {}, "pr": ["m::a"]}"#;

fn result(name: &str, summary: &str) -> String {
    format!(
        "Thread 0: Checking harness {name}...\nThread 0: \nVERIFICATION RESULT:\n ** {summary}\n \
         ** 1 of 1 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\nVerification Time: 1.5s\n"
    )
}

fn counted(files: &[(&str, String)]) -> Result<String, String> {
    let scratch = Scratch::new("kani-counts");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    for (path, text) in [
        (EXPECTED, DECLARATION),
        (VERUS, r#"{"tests": {}}"#),
        (INVENTORY, r#"{"rows": []}"#),
    ] {
        let path = scratch.0.join(path);
        fs::create_dir_all(path.parent().expect("a directory")).expect("the directory is made");
        fs::write(path, text).expect("the declaration is written");
    }
    for (name, text) in files {
        fs::write(evidence.join(Path::new(name)), text).expect("the output is written");
    }
    counts(&scratch.0, &evidence).map_err(|error| match error {
        Error::Refusal(refusal) => refusal.reason().to_owned(),
        other => other.to_string(),
    })
}

#[test]
fn the_member_takes_each_reported_count_and_keeps_the_others() {
    let first = result("m::b", "0 of 12 failed");
    let unreachable = result("m::new", "0 of 7 failed (2 unreachable)");
    assert_eq!(
        counted(&[("kani-1.txt", first.clone()), ("kani-2.txt", unreachable)]).unwrap(),
        "  \"checks\": {\n    \"m::a\": 9,\n    \"m::b\": 12,\n    \"m::new\": 7\n  },\n"
    );
    let compared = result("m::new", "0 of 8 failed");
    let without = result("m::new", "0 of 99 failed");
    assert_eq!(
        counted(&[
            ("compare-with.txt", compared),
            ("compare-without.txt", without)
        ])
        .unwrap(),
        "  \"checks\": {\n    \"m::a\": 9,\n    \"m::b\": 9,\n    \"m::new\": 8\n  },\n"
    );
}

#[test]
fn an_output_that_gives_no_count_of_a_declared_harness_is_refused() {
    for (files, reason) in [
        (
            vec![("kani.argv", "cargo\n".to_owned())],
            "the evidence holds no result of a Kani run",
        ),
        (
            vec![("kani.txt", result("m::other", "0 of 3 failed"))],
            "kani.txt reports m::other, which the declaration lacks",
        ),
        (
            vec![("kani.txt", result("m::a", "1 of 3 failed"))],
            "m::a has no one summary of checks that all hold in kani.txt",
        ),
    ] {
        assert_eq!(counted(&files).unwrap_err(), reason);
    }
}
