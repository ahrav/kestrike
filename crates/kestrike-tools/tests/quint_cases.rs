#![cfg(target_os = "linux")]
//! `quint-check cases`, started as this build's binary: the whole listing, the listing of the fields
//! alone and the listing of named cases, and each refusal's exit status and line.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kestrike_tools::json::{self, Value};

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `copied` makes a scratch top whose `quint` holds a copy of each file of the checkout's `quint` but
/// `skipped`, and whose `crates` links to the checkout's `crates`, where the replay inputs read their
/// committed traces.
fn copied(skipped: &str) -> Scratch {
    let top = Scratch::within(scratch_root(), "quint-cases");
    fs::create_dir(top.0.join("quint")).expect("quint is made");
    std::os::unix::fs::symlink(tree().join("crates"), top.0.join("crates"))
        .expect("the link to the committed traces is made");
    for entry in fs::read_dir(tree().join("quint")).expect("quint reads") {
        let entry = entry.expect("the entry reads");
        let kind = entry.file_type().expect("the entry's type reads");
        if kind.is_file() && entry.file_name() != skipped {
            fs::copy(entry.path(), top.0.join("quint").join(entry.file_name()))
                .expect("the file is copied");
        }
    }
    top
}

fn cases(top: &Path, operands: &[&str]) -> Output {
    Command::new(BINARY)
        .arg(top)
        .args(["quint-check", "cases"])
        .args(operands)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the command runs")
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the text is UTF-8"),
        other => panic!("a text: {other:?}"),
    }
}

#[test]
fn a_missing_model_ends_the_listing_with_the_library_s_sentence_and_exit_2() {
    let whole = copied("");
    let listing = cases(&whole.0, &[]);
    assert_eq!(listing.status.code(), Some(0), "{listing:?}");
    let top = copied("session.qnt");
    let listing = cases(&top.0, &[]);
    assert_eq!(listing.status.code(), Some(2), "{listing:?}");
    assert!(listing.stdout.is_empty(), "{listing:?}");
    let error = String::from_utf8_lossy(&listing.stderr);
    let place = top.0.to_str().expect("the scratch path is text");
    assert_eq!(
        error.replace(place, "{top}"),
        "{top}/quint/session.qnt: No such file or directory (os error 2)\n"
    );
}

#[test]
fn an_operand_of_another_form_behind_cases_ends_2_with_one_line() {
    for operands in [
        &["typecheck"][..],
        &["--case"],
        &["--fields", "--case", "typecheck"],
        &["--case=typecheck"],
    ] {
        let listing = cases(&tree(), operands);
        assert_eq!(listing.status.code(), Some(2), "{listing:?}");
        assert!(listing.stdout.is_empty(), "{listing:?}");
        assert_eq!(
            String::from_utf8_lossy(&listing.stderr),
            "quint-check: error: cases takes no operand, --fields, or --case NAME pairs\n"
        );
    }
    for (operands, line) in [
        (
            &["--case", "read-safety", "--case", "read-safety"][..],
            "quint-check: error: cases names 'read-safety' twice\n",
        ),
        (
            &["--case", "read-safety", "--case", "nope"],
            "quint-check: error: unknown cases: ['nope']\n",
        ),
    ] {
        let listing = cases(&tree(), operands);
        assert_eq!(listing.status.code(), Some(2), "{listing:?}");
        assert!(listing.stdout.is_empty(), "{listing:?}");
        assert_eq!(String::from_utf8_lossy(&listing.stderr), line);
    }
}

fn listed(listing: &Output) -> Vec<Value> {
    assert_eq!(listing.status.code(), Some(0), "{listing:?}");
    assert!(listing.stderr.is_empty(), "{listing:?}");
    let text = std::str::from_utf8(&listing.stdout).expect("the listing is text");
    match json::parse_unique(text) {
        Ok(Value::Array(listed)) => listed,
        other => panic!("the listing is an array: {other:?}"),
    }
}

fn member<'a>(case: &'a Value, name: &str) -> &'a Value {
    match case {
        Value::Object(members) => members.get(name).expect("the member stands"),
        other => panic!("a listed case is an object: {other:?}"),
    }
}

fn names(listed: &[Value]) -> Vec<&str> {
    listed
        .iter()
        .map(|case| text(member(case, "name")))
        .collect()
}

/// The three forms list one roster, the registry's names. The whole listing holds each case with
/// its input texts, `cases --fields` with empty inputs and a null module, and `cases --case NAME`
/// pairs list the named cases alone, in the runner's order, each as the whole listing holds it. A
/// case without a model edit reads its family's model as it stands under `quint/`.
#[test]
fn the_three_forms_list_the_registry_s_cases_and_agree_on_each() {
    let whole = listed(&cases(&tree(), &[]));
    let fields = listed(&cases(&tree(), &["--fields"]));
    assert_eq!(names(&whole), names(&fields));
    let registry = fs::read_to_string(tree().join("verification/quint/expected.json"));
    let registry = json::parse_unique(&registry.expect("the registry reads"));
    let registry = registry.expect("the registry is JSON");
    let Value::Object(pinned) = member(&registry, "cases") else {
        panic!("the registry's cases are an object");
    };
    let mut pinned: Vec<&str> = pinned
        .iter()
        .map(|(name, _)| name.to_str().expect("a UTF-8 name"))
        .collect();
    let mut roster = names(&whole);
    pinned.sort_unstable();
    roster.sort_unstable();
    assert_eq!(roster, pinned);
    for case in &fields {
        let name = text(member(case, "name"));
        assert_eq!(json::text(member(case, "inputs")), "{}", "{name}");
        assert_eq!(member(case, "module"), &Value::Null, "{name}");
    }
    let of = |name: &str| {
        let case = whole.iter().find(|case| text(member(case, "name")) == name);
        case.unwrap_or_else(|| panic!("no case is named {name}"))
    };
    let wanted = ["read-safety", "typecheck"];
    for (name, model) in wanted.into_iter().zip(["read.qnt", "session.qnt"]) {
        let file = fs::read_to_string(tree().join("quint").join(model)).expect("the model reads");
        assert!(
            text(member(member(of(name), "inputs"), model)) == file,
            "{name}"
        );
    }
    let named = listed(&cases(&tree(), &["--case", wanted[0], "--case", wanted[1]]));
    assert_eq!(named, [of(wanted[1]).clone(), of(wanted[0]).clone()]);
}

/// The fields and a listing of named cases read the input texts of no case they leave out: in a
/// checkout without `tenure.qnt`, which the inputs of the family `tenure` read, the fields list
/// every case and a case of another family lists whole, while the whole listing and a named case
/// of `tenure` end 2 with the library's sentence.
#[test]
fn a_listing_reads_the_input_texts_of_the_cases_it_holds_alone() {
    let top = copied("tenure.qnt");
    let place = top.0.to_str().expect("the scratch path is text");
    let sentence = "{top}/quint/tenure.qnt: No such file or directory (os error 2)\n";
    let fields = listed(&cases(&top.0, &["--fields"]));
    let tenure = fields
        .iter()
        .find(|case| {
            text(member(case, "family")) == "tenure" && text(member(case, "command")) == "tlc"
        })
        .map(|case| text(member(case, "name")))
        .expect("the family lists a tlc case");
    let named = listed(&cases(&top.0, &["--case", "read-safety"]));
    assert_eq!(named.len(), 1);
    assert_ne!(json::text(member(&named[0], "inputs")), "{}");
    for operands in [&[][..], &["--case", tenure]] {
        let listing = cases(&top.0, operands);
        assert_eq!(listing.status.code(), Some(2), "{listing:?}");
        assert!(listing.stdout.is_empty(), "{listing:?}");
        let error = String::from_utf8_lossy(&listing.stderr);
        assert_eq!(error.replace(place, "{top}"), sentence);
    }
}
