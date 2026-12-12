//! Each test of the base's read builds a scratch Git repository and passes its top to the call.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use super::contract::{
    Change, UNCOMPARED, base_contract, contract_command, contract_judgment, names_record,
};
use super::register::Files;
use super::report::Refusal;
use crate::environ::{Environ, set};
use crate::json::{self, Object, Text, Value};
use crate::measurement_frame::tracked_tree::{commit, environ, git, repository};

const CATALOG: &str = "verification/obligations.json";

fn object(text: &str) -> Object {
    match json::parse(text).unwrap_or_else(|error| panic!("{text}: {error}")) {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

fn catalog(records: &[(&str, &str)]) -> String {
    let records: Vec<String> = records
        .iter()
        .map(|(id, invariant)| format!(r#"{{"id": "{id}", "invariant": "{invariant}"}}"#))
        .collect();
    format!(r#"{{"records": [{}]}}"#, records.join(", "))
}

fn files(rows: &[(&str, &str)]) -> Files {
    rows.iter()
        .map(|(name, row)| (Text::from(*name), object(row)))
        .collect()
}

fn records(refusals: &[Refusal]) -> Vec<String> {
    refusals
        .iter()
        .map(|refusal| {
            assert_eq!(refusal.code, "contract-change");
            json::line(&refusal.record)
        })
        .collect()
}

fn write(top: &Path, name: &str, text: &str) {
    let path = top.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn crash<T>(result: Result<T, super::fault::Fault>) -> String {
    match result {
        Ok(_) => panic!("the call returns a crash"),
        Err(crash) => crash.to_string(),
    }
}

#[test]
fn a_row_names_a_record_by_its_reference_or_its_whole_id() {
    let names = |row: &str| names_record(&object(row), &"cold-read".into());
    assert!(names(r#"{"property_action": {"reference": "cold-read"}}"#));
    assert!(!names(
        r#"{"property_action": {"reference": "cold-read-twice"}}"#
    ));
    assert!(!names(r#"{"property_action": "cold-read"}"#));
    assert!(!names(r#"{"changed": ["cold-read"]}"#));
    for changed in [
        "cold-read",
        "the invariant of cold-read, reworded",
        "(cold-read)",
        "warm-cold-read and cold-read",
        "écold-readé",
        "_cold-read_",
    ] {
        assert!(
            names(&format!(r#"{{"changed": "{changed}"}}"#)),
            "{changed}"
        );
    }
    for changed in [
        "warm-cold-read",
        "cold-read-twice",
        "cold-reads",
        "xcold-read",
        "cold-read2",
        "Cold-read",
        "cold read",
    ] {
        assert!(
            !names(&format!(r#"{{"changed": "{changed}"}}"#)),
            "{changed}"
        );
    }
}

#[test]
fn each_changed_record_needs_a_row_that_names_it() {
    let head = json::parse(
        r#"{"records": [{"id": "same", "invariant": "one"}, {"id": "named", "invariant": "NEW"},
            {"id": "unnamed", "invariant": "NEW"}, {"id": "fresh", "invariant": "new"},
            {"id": "bare"}, {"id": 7, "invariant": "x"}, "text"]}"#,
    )
    .unwrap();
    let invariants: HashMap<Text, Value> = [
        ("same", Value::String("one".into())),
        ("named", Value::String("old".into())),
        ("unnamed", Value::String("old".into())),
        ("bare", Value::Null),
    ]
    .into_iter()
    .map(|(id, invariant)| (Text::from(id), invariant))
    .collect();
    let rows = files(&[
        ("zeta", r#"{"kind": "contract-change", "changed": "named"}"#),
        (
            "alpha",
            r#"{"kind": "contract-change", "property_action": {"reference": "named"}}"#,
        ),
        (
            "held",
            r#"{"kind": "contract-change", "changed": "unnamed"}"#,
        ),
        ("incident", r#"{"kind": "incident", "changed": "unnamed"}"#),
    ]);
    let held: HashSet<Text> = [Text::from("held")].into();
    let (refusals, changes) = contract_judgment(&head, &rows, &invariants, &held).unwrap();
    let change = |record: &str, rows: &[&str]| Change {
        record: record.into(),
        rows: rows.iter().map(|row| Text::from(*row)).collect(),
    };
    assert_eq!(
        changes,
        [change("named", &["alpha", "zeta"]), change("unnamed", &[])]
    );
    assert_eq!(records(&refusals), [r#""unnamed""#]);
    assert_eq!(
        refusals[0].reason.to_string(),
        "the invariant of unnamed differs from the base's, and no contract-change row that the base lacks names the record: add one under verification/intake/ whose property_action holds the record's id as its reference or whose changed text holds it"
    );
    assert_eq!(
        crash(contract_judgment(&Value::Null, &rows, &invariants, &held)),
        "AttributeError: 'NoneType' object has no attribute 'get'"
    );
}

#[test]
fn no_base_compares_nothing_and_says_so() {
    let compared = contract_command(
        Path::new("/nonexistent"),
        &Value::Null,
        None,
        &Environ::new(),
    )
    .unwrap();
    assert!(compared.refusals.is_empty());
    assert_eq!(
        json::line(&Value::Object(compared.extra)),
        r#"{"contract_base": null, "contract_changes": null}"#
    );
    assert_eq!(compared.notice, Some(UNCOMPARED));
}

#[test]
fn the_tree_is_judged_against_the_merge_base() {
    let first = catalog(&[("kept", "one"), ("moved", "two")]);
    let old = r#"{"id": "old", "kind": "contract-change", "changed": "moved"}"#;
    let scratch = repository(
        "contract-base",
        &[
            (CATALOG, first.as_bytes()),
            ("verification/intake/old.json", old.as_bytes()),
        ],
    );
    let top = &scratch.0;
    let fork = commit(top, "fork");
    git(top, &["checkout", "--quiet", "-b", "side"]);
    write(
        top,
        CATALOG,
        &catalog(&[("kept", "side"), ("moved", "two")]),
    );
    commit(top, "side");
    git(top, &["checkout", "--quiet", "-"]);
    let now = catalog(&[("kept", "one"), ("moved", "TWO"), ("fresh", "three")]);
    write(top, CATALOG, &now);
    commit(top, "head");
    let head = json::parse(&now).unwrap();
    let compare = || contract_command(top, &head, Some(OsStr::new("side")), &environ()).unwrap();
    let compared = compare();
    assert_eq!(records(&compared.refusals), [r#""moved""#]);
    assert_eq!(
        json::line(&Value::Object(compared.extra)),
        format!(
            r#"{{"contract_base": "{fork}", "contract_changes": [{{"record": "moved", "rows": []}}]}}"#
        )
    );
    assert_eq!(compared.notice, None);
    let new = r#"{"id": "new", "kind": "contract-change", "changed": "moved: reworded"}"#;
    write(top, "verification/intake/new.json", new);
    let compared = compare();
    assert!(compared.refusals.is_empty());
    assert_eq!(
        json::line(&Value::Object(compared.extra)),
        format!(
            r#"{{"contract_base": "{fork}", "contract_changes": [{{"record": "moved", "rows": ["new"]}}]}}"#
        )
    );
    let base = base_contract(top, OsStr::new("side"), &environ()).unwrap();
    assert_eq!(base.rows, [Text::from("old")].into());
    assert_eq!(base.invariants.len(), 2);
}

#[test]
fn a_base_git_cannot_compare_is_a_crash() {
    let scratch = repository("contract-crash", &[(CATALOG, b"{")]);
    let top = &scratch.0;
    let broken = commit(top, "broken");
    write(top, CATALOG, "[]");
    let array = commit(top, "array");
    write(top, CATALOG, r#"{"records": null}"#);
    let null = commit(top, "null");
    write(top, CATALOG, r#"{"records": [], "records": []}"#);
    let repeat = commit(top, "repeat");
    write(top, CATALOG, &catalog(&[("a", "one")]));
    commit(top, "head");
    let read = |base: &str, environ: &Environ| crash(base_contract(top, OsStr::new(base), environ));
    let unreadable =
        |commit: &str, reason: &str| format!("Crash: unreadable {CATALOG} at {commit}: {reason}");
    assert_eq!(
        read("nowhere", &environ()),
        "Crash: --base 'nowhere' names no commit of this checkout"
    );
    assert_eq!(
        read("--help", &environ()),
        "Crash: --base '--help' names no commit of this checkout"
    );
    assert_eq!(
        read(&broken, &environ()),
        unreadable(&broken, "expected a key at byte 1")
    );
    assert_eq!(
        read(&array, &environ()),
        unreadable(&array, "'list' object has no attribute 'get'")
    );
    assert_eq!(
        read(&null, &environ()),
        unreadable(&null, "'NoneType' object is not iterable")
    );
    assert_eq!(
        read(&repeat, &environ()),
        unreadable(&repeat, "repeats the member 'records'")
    );
    let branch = git(top, &["rev-parse", "--abbrev-ref", "HEAD"]).stdout;
    let branch = String::from_utf8(branch).unwrap();
    git(top, &["checkout", "--quiet", "--orphan", "lonely"]);
    commit(top, "lonely");
    git(top, &["checkout", "--quiet", branch.trim()]);
    assert_eq!(
        read("lonely", &environ()),
        "Crash: --base 'lonely' shares no history with HEAD"
    );
    let mut pathless = environ();
    set(&mut pathless, "PATH", "/nonexistent".into());
    assert_eq!(
        read("HEAD", &pathless),
        "Crash: git rev-parse cannot run: [Errno 2] No such file or directory: 'git'"
    );
}

#[test]
fn the_base_is_read_from_the_checkout_s_own_repository() {
    let scratch = repository(
        "contract-own",
        &[(CATALOG, catalog(&[("a", "own")]).as_bytes())],
    );
    let own = commit(&scratch.0, "own");
    let other = repository(
        "contract-other",
        &[(CATALOG, catalog(&[("a", "other")]).as_bytes())],
    );
    commit(&other.0, "other");
    let plain = base_contract(&scratch.0, OsStr::new("HEAD"), &environ()).unwrap();
    assert_eq!(plain.commit.to_string(), own);
    assert_eq!(
        plain.invariants.get(&Text::from("a")),
        Some(&Value::String("own".into()))
    );
    for (name, place) in [
        ("GIT_DIR", ".git"),
        ("GIT_COMMON_DIR", ".git"),
        ("GIT_OBJECT_DIRECTORY", ".git/objects"),
    ] {
        let mut pointed = environ();
        set(&mut pointed, name, other.0.join(place).into());
        let read = base_contract(&scratch.0, OsStr::new("HEAD"), &pointed).unwrap();
        assert_eq!(read, plain, "{name}");
    }
}

#[test]
fn the_base_is_read_with_the_caller_s_replace_refs() {
    let scratch = repository(
        "contract-replace",
        &[(CATALOG, catalog(&[("a", "one")]).as_bytes())],
    );
    let top = &scratch.0;
    let root = commit(top, "root");
    let base = commit(top, "base");
    let head = commit(top, "head");
    // Replacing the base with another root keeps the history acyclic.
    git(top, &["checkout", "--quiet", "--orphan", "stand-in"]);
    write(top, CATALOG, &catalog(&[("a", "replacement")]));
    write(top, "verification/intake/row.json", "{}");
    let stand_in = commit(top, "stand-in");
    git(top, &["checkout", "--quiet", "--detach", &head]);
    git(top, &["replace", &base, &stand_in]);
    let assert_base = |environ: &Environ, invariant: &str, rows: &[&str]| {
        let read = base_contract(top, OsStr::new(&base), environ).unwrap();
        assert_eq!(read.commit, Text::from(base.as_str()));
        assert_eq!(
            read.invariants.get(&Text::from("a")),
            Some(&Value::String(invariant.into()))
        );
        let rows: HashSet<Text> = rows.iter().map(|row| Text::from(*row)).collect();
        assert_eq!(read.rows, rows);
    };
    let mut unreplaced = environ();
    set(&mut unreplaced, "GIT_NO_REPLACE_OBJECTS", "1".into());
    assert_base(&environ(), "replacement", &["row"]);
    assert_base(&unreplaced, "one", &[]);
    // The stand-in is a root commit, so with replace refs the ancestry of `HEAD` ends at `base`.
    assert_eq!(
        crash(base_contract(top, OsStr::new(&root), &environ())),
        format!("Crash: --base '{root}' shares no history with HEAD")
    );
    let read = base_contract(top, OsStr::new(&root), &unreplaced).unwrap();
    assert_eq!(read.commit, Text::from(root.as_str()));
}
