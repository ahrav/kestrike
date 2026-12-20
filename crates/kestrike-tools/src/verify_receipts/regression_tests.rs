//! `regression_gap` gives one sentence for each way a test id fails to name a `#[test]` function
//! of its file: an invalid id, a predicate the formula reader cannot parse, conditions that are
//! jointly unsatisfiable or unweighable, an unreadable source, and a path with no such function.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use super::regression::Regressions;
use super::rows::Target;
use crate::json::{Integer, Text, Value};
use crate::paths::tests::Scratch;

fn written(top: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = top.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create_new(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
}

const ROOT: &str = "\
#![cfg(feature = \"root\")]
#[cfg(unix)]
mod inline {
    #[cfg(target_os = \"linux\")]
    #[test]
    fn held() {}
    #[cfg(all(target_os = \"macos\", target_os = \"linux\"))]
    #[test]
    fn unmet() {}
    #[cfg(not(a, b))]
    #[test]
    fn torn() {}
    #[cfg(any())]
    #[cfg(not(a, b))]
    #[test]
    fn gated() {}
    #[test]
    fn gated() {}
    fn helper() {}
    mod filed;
}
#[cfg(any(a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13, a14, a15, a16, a17))]
mod wide {
    #[test]
    fn many() {}
}
#[cfg(not(test))]
mod untested {
    #[test]
    fn never() {}
}
#[path = \"missing.rs\"]
mod lost;
";

#[test]
fn each_way_an_id_names_no_test_of_its_file_has_its_sentence() {
    let scratch = Scratch::new("regression-gaps");
    written(
        &scratch.0,
        &[
            ("crates/demo/src/lib.rs", ROOT),
            (
                "crates/demo/src/inline/filed.rs",
                "#[test]\nfn in_file() {}\n",
            ),
        ],
    );
    let top = scratch.0.canonicalize().unwrap();
    let crate_dir = top.join("crates/demo");
    let target = |file: &str| Target {
        file: crate_dir.join(file),
        crate_dir: crate_dir.clone(),
        roots: vec![crate_dir.join("src/lib.rs")],
    };
    let mut regressions = Regressions::new(&scratch.0);
    let mut gap = |file: &str, test: Value| {
        let gap = regressions.regression_gap(&target(file), &test).unwrap();
        gap.map(|text| text.to_str().unwrap().to_owned())
    };
    let id = |test: &str| Value::String(Text::from(test));
    let root = "src/lib.rs";
    for test in ["inline::held", "inline::helper_absent"] {
        let held = gap(root, id(test));
        assert_eq!(held.is_none(), test == "inline::held", "{test}: {held:?}");
    }
    assert_eq!(
        gap("src/inline/filed.rs", id("inline::filed::in_file")),
        None
    );
    let sentences = [
        (
            id("inline::held::"),
            "fix.regression test 'inline::held::' is no test ID",
        ),
        (
            id("r#mod::held"),
            "fix.regression test 'r#mod::held' is no test ID",
        ),
        (
            id("inline:held"),
            "fix.regression test 'inline:held' is no test ID",
        ),
        (
            id("::inline::held"),
            "fix.regression test '::inline::held' is no test ID",
        ),
        (
            id("inline:::held"),
            "fix.regression test 'inline:::held' is no test ID",
        ),
        (
            id("inline::::held"),
            "fix.regression test 'inline::::held' is no test ID",
        ),
        (
            id("inline::9held"),
            "fix.regression test 'inline::9held' is no test ID",
        ),
        (
            id("\u{e9}t\u{e9}"),
            "fix.regression test '\u{e9}t\u{e9}' is no test ID",
        ),
        (
            Value::Integer(Integer::from(5_u64)),
            "fix.regression test 5 is no test ID",
        ),
        (Value::Null, "fix.regression test None is no test ID"),
        (
            id("inline::unmet"),
            "fix.regression test 'inline::unmet' stands under conditions that no build meets together: cfg(feature = \"root\"), cfg(unix), cfg(all(target_os = \"macos\", target_os = \"linux\"))",
        ),
        (
            id("untested::never"),
            "fix.regression test 'untested::never' stands under conditions that no build meets together: cfg(feature = \"root\"), cfg(not(test))",
        ),
        (
            id("inline::torn"),
            "fix.regression test 'inline::torn' stands under conditions that cannot be weighed: cfg(not(a, b)) does not parse",
        ),
        (
            id("inline::gated"),
            "fix.regression test 'inline::gated' stands under conditions that cannot be weighed: cfg(not(a, b)) does not parse",
        ),
        (
            id("wide::many"),
            "fix.regression test 'wide::many' stands under conditions that cannot be weighed: 18 options and key-value pairs stand in the conditions, more than 16",
        ),
        (
            id("inline::helper"),
            "fix.regression 'crates/demo/src/lib.rs' declares no #[test] fn 'inline::helper'",
        ),
        (
            id("inline::filed::in_file"),
            "fix.regression 'crates/demo/src/lib.rs' declares no #[test] fn 'inline::filed::in_file'",
        ),
        (
            id("absent::held"),
            "fix.regression 'crates/demo/src/lib.rs' declares no #[test] fn 'absent::held'",
        ),
    ];
    for (test, sentence) in sentences {
        assert_eq!(gap(root, test).as_deref(), Some(sentence));
    }
    let lost = gap(root, id("lost::held")).unwrap();
    let head = "fix.regression test 'lost::held' cannot be resolved: ";
    assert!(lost.starts_with(head), "{lost}");
    assert!(lost.contains("missing.rs cannot be read: "), "{lost}");
    let long = vec!["inline"; 130].join("::");
    let named = regressions
        .regression_gap(&target(root), &id(&long))
        .unwrap();
    assert_eq!(
        named.map(|text| text.to_string()),
        Some(format!(
            "fix.regression 'crates/demo/src/lib.rs' declares no #[test] fn '{long}'"
        ))
    );
    // A name is an ASCII letter or `_` and then at most 199 letters, numbers and `_` of any script,
    // counted as characters: U+00E9 is a letter of two bytes and U+00B2 a number, and U+0345 is a
    // combining mark, which is alphabetic and neither.
    let full = format!("a{}", "\u{e9}".repeat(199));
    let names = [
        ("inline::h\u{e9}ld\u{b2}".to_owned(), true),
        (format!("inline::{full}"), true),
        (format!("{full}::{full}"), true),
        (format!("inline::{full}b"), false),
        (format!("{full}b::held"), false),
        ("inline::held\u{345}".to_owned(), false),
    ];
    for (test, is_id) in names {
        let sentence = if is_id {
            format!("fix.regression 'crates/demo/src/lib.rs' declares no #[test] fn '{test}'")
        } else {
            format!("fix.regression test '{test}' is no test ID")
        };
        let gap = regressions
            .regression_gap(&target(root), &id(&test))
            .unwrap();
        assert_eq!(gap.map(|text| text.to_string()), Some(sentence));
    }
}
