use std::ffi::OsString;
use std::fs;
use std::path::Path;

use super::command::{Declared, run_declared};
use crate::environ::Environ;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

fn laid(scratch: &Path, text: &str) -> String {
    let directory = scratch.join("verification/quint");
    fs::create_dir_all(&directory).expect("the registry's directory is made");
    fs::write(directory.join("expected.json"), text).expect("the registry is written");
    hexdigest(text.as_bytes())
}

fn started(top: &Path, declared: Declared<'_>, words: &[&str]) -> (u8, String, String) {
    let args: Vec<OsString> = words.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run_declared(top, &args, &Environ::new(), declared, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the streams are UTF-8");
    (code, text(out), text(err))
}

fn top() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

#[test]
fn blocked_cases_reads_the_registry_below_the_declared_directory() {
    let scratch = Scratch::new("judge-quint-declared");
    let digest = laid(&scratch.0, "{\"blocked\": {}}\n");
    let declared = Declared::new(&|_| true, &scratch.0);
    let (code, out, err) = started(top(), declared, &["blocked-cases"]);
    assert_eq!((code, err.as_str()), (0, ""));
    let printed = json::parse_unique(out.trim_end()).expect("the document is JSON");
    let Value::Object(printed) = printed else {
        panic!("the document is an object");
    };
    assert_eq!(printed.get("sha256"), Some(&Value::String(digest.into())));
    let (code, checkout, err) = started(top(), Declared::checkout(top()), &["blocked-cases"]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_ne!(checkout, out);
}

#[test]
fn trees_refuses_a_declared_registry_without_install_digests_by_its_path() {
    let scratch = Scratch::new("judge-quint-declared");
    laid(&scratch.0, "{}\n");
    let declared = Declared::new(&|_| true, &scratch.0);
    let words = ["trees", "--node", "node", "--modules", "modules"];
    let (code, out, err) = started(top(), declared, &words);
    let path = scratch.0.join("verification/quint/expected.json");
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(
        err.starts_with(&format!(
            "judge-quint: {} declares no node or quint install digest: ",
            path.display()
        )),
        "{err}"
    );
}

#[test]
fn outcomes_lists_the_admitted_cases_alone() {
    let declared = Declared::new(&|name| name == "typecheck", top());
    let (code, out, err) = started(top(), declared, &["outcomes"]);
    assert_eq!((code, err.as_str()), (0, ""));
    let printed = json::parse_unique(out.trim_end()).expect("the document is JSON");
    let Value::Object(printed) = printed else {
        panic!("the document is an object");
    };
    let names: Vec<String> = printed.iter().map(|(name, _)| name.to_string()).collect();
    assert_eq!(names, ["typecheck"]);
}

#[test]
fn properties_reads_the_admitted_cases_alone() {
    let listed = |declared: Declared<'_>| {
        let (code, out, err) = started(top(), declared, &["properties", "mint.qnt"]);
        assert_eq!((code, err.as_str()), (0, ""));
        let printed = json::parse_unique(out.trim_end()).expect("the document is JSON");
        let Value::Object(printed) = printed else {
            panic!("the document is an object");
        };
        match printed.get("properties") {
            Some(Value::Array(names)) => names.len(),
            other => panic!("the properties are {other:?}"),
        }
    };
    assert!(listed(Declared::checkout(top())) > 0);
    let without = Declared::new(&|name| !name.starts_with("mint-"), top());
    assert_eq!(listed(without), 0);
}
