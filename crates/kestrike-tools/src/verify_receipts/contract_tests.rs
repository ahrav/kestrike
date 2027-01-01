//! Each test of the base's read builds a scratch Git repository and passes its top to the call.
//! `record` writes a record the catalog's shape rule admits, and a case that feeds another shape
//! writes it out.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use super::contract::{
    Change, Compared, UNCOMPARED, base_contract, contract_judgment, names_record,
};
use super::fault::Fault;
use super::register::{Files, register_rows};
use super::report::Refusal;
use super::shared::READ_LIMIT;
use super::test_support::{BUFFER_NO_ROOM, ROOM, no_room, padded, wide};
use crate::environ::{Environ, get, set};
use crate::fixtures::tests::script;
use crate::heap::{limited, refusals};
use crate::json::{self, Object, Text, Value};
use crate::measurement_frame::test_support::shell_word;
use crate::measurement_frame::tracked_tree::{commit, environ, git, repository, starts};
use crate::paths::tests::Scratch;

const CATALOG: &str = "verification/obligations.json";
const INVENTORY: &str = "scripts/test-inventory.json";
const REPORT: &str = "crates/kestrike/src/failover/report/contract.json";
const STATUS: &str = "crates/kestrike/src/failover/report/status_contract.json";

fn object(text: &str) -> Object {
    match json::parse(text).unwrap_or_else(|error| panic!("{text}: {error}")) {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

const NEEDS_FIELDS: &str = "needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";

fn record(id: &str, invariant: &str) -> String {
    format!(
        r#"{{"id": "{id}", "property": "p", "transition": "t", "invariant": "{invariant}", "job": "workspace", "tests": ["unit::one"], "controls": [], "reference": "r"}}"#
    )
}

fn catalog(records: &[(&str, &str)]) -> String {
    let records: Vec<String> = records
        .iter()
        .map(|(id, invariant)| record(id, invariant))
        .collect();
    format!(r#"{{"records": [{}]}}"#, records.join(", "))
}

fn files(rows: &[(&str, &str)]) -> Files {
    rows.iter()
        .map(|(name, row)| (Text::from(*name), object(row)))
        .collect()
}

fn contract_command(
    top: &Path,
    catalog: &Value,
    base: Option<&OsStr>,
    environ: &Environ,
    fuzz: &[Text],
) -> Result<Compared, Fault> {
    let (rows, _) = register_rows(&top.join("verification/intake"), &mut |_, _| {})?;
    super::contract::contract_command(top, catalog, base, environ, fuzz, &rows)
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

fn said(refusals: &[Refusal]) -> Vec<(&str, String, String)> {
    let line = |refusal: &Refusal| {
        let record = json::line(&refusal.record);
        (refusal.code, record, refusal.reason.to_string())
    };
    refusals.iter().map(line).collect()
}

fn write(top: &Path, name: &str, text: &str) {
    let path = top.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub(super) fn crash<T>(result: Result<T, super::fault::Fault>) -> String {
    match result {
        Ok(_) => panic!("the call returns a crash"),
        Err(crash) => crash.to_string(),
    }
}

/// Commands using the returned `Environ` resolve `git` to the stand-in first. The stand-in appends
/// the space-joined arguments after `-C <top>` to `log` and executes the first `case` arm in
/// `answers` that matches that text. If execution reaches `esac`, the stand-in restores `PATH`
/// from [`environ`] and delegates to `git`.
pub(super) fn stand_in(directory: &Path, log: &Path, answers: &str) -> Environ {
    let mut environ = environ();
    let path = get(&environ, "PATH").cloned().unwrap_or_default();
    script(
        &directory.join("git"),
        &format!(
            "#!/bin/sh\ntop=\"$2\"\nshift 2\nline=\"$*\"\nprintf '%s\\n' \"$line\" >> {}\ncase \"$line\" in\n{answers}\nesac\nPATH={}\nexport PATH\nexec git -C \"$top\" \"$@\"\n",
            shell_word(log),
            shell_word(&path),
        ),
    );
    let mut first = directory.as_os_str().to_owned();
    first.push(":");
    first.push(&path);
    set(&mut environ, "PATH", first);
    environ
}

pub(super) fn blob_id(top: &Path, commit: &str, name: &str) -> String {
    let id = git(top, &["rev-parse", &format!("{commit}:{name}")]).stdout;
    String::from_utf8(id).unwrap().trim().to_owned()
}

#[test]
fn a_row_names_a_record_by_its_reference_or_its_whole_id() {
    let names = |row: &str| names_record(&object(row), &"cold-read".into());
    let referred = |changed: &str| {
        names(&format!(
            r#"{{"changed": {changed}, "property_action": {{"reference": "cold-read"}}}}"#
        ))
    };
    assert!(referred(r#""a clause is added""#));
    assert!(!names(r#"{"property_action": {"reference": "cold-read"}}"#));
    for changed in ["\"\"", "\" \\t\"", r#"["cold-read"]"#, "null", "7"] {
        assert!(
            !referred(changed),
            "a reference beside the changed member {changed} names no record"
        );
    }
    assert!(!names(
        r#"{"changed": "reworded", "property_action": {"reference": "cold-read-twice"}}"#
    ));
    assert!(!names(
        r#"{"changed": "reworded", "property_action": "cold-read"}"#
    ));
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
    let head = json::parse(&catalog(&[
        ("same", "one"),
        ("named", "NEW"),
        ("unnamed", "NEW"),
        ("unstated", "NEW"),
        ("fresh", "new"),
    ]))
    .unwrap();
    let invariants: HashMap<Text, Value> = [
        ("same", Value::String("one".into())),
        ("named", Value::String("old".into())),
        ("unnamed", Value::String("old".into())),
        ("unstated", Value::String("old".into())),
    ]
    .into_iter()
    .map(|(id, invariant)| (Text::from(id), invariant))
    .collect();
    let rows = files(&[
        ("zeta", r#"{"kind": "contract-change", "changed": "named"}"#),
        (
            "alpha",
            r#"{"kind": "contract-change", "changed": "a clause is added", "property_action": {"reference": "named"}}"#,
        ),
        (
            "bare",
            r#"{"kind": "contract-change", "property_action": {"reference": "unstated"}}"#,
        ),
        (
            "blank",
            r#"{"kind": "contract-change", "changed": " ", "property_action": {"reference": "unstated"}}"#,
        ),
        (
            "held",
            r#"{"kind": "contract-change", "changed": "unnamed"}"#,
        ),
        ("incident", r#"{"kind": "incident", "changed": "unnamed"}"#),
    ]);
    let held: HashSet<Text> = [Text::from("held")].into();
    let (refusals, changes) = contract_judgment(&head, &rows, &invariants, &held, &[]).unwrap();
    let change = |record: &str, rows: &[&str]| Change {
        record: record.into(),
        rows: rows.iter().map(|row| Text::from(*row)).collect(),
    };
    assert_eq!(
        changes,
        [
            change("named", &["alpha", "zeta"]),
            change("unnamed", &[]),
            change("unstated", &[])
        ],
        "a row that states nothing in changed is credited to no record, its reference included"
    );
    assert_eq!(records(&refusals), [r#""unnamed""#, r#""unstated""#]);
    assert_eq!(
        refusals[0].reason.to_string(),
        "the invariant of unnamed differs from the base's, and no contract-change row that the base lacks names the record: add one under verification/intake/ whose property_action holds the record's id as its reference or whose changed text holds it"
    );
    assert_eq!(
        crash(contract_judgment(
            &Value::Null,
            &rows,
            &invariants,
            &held,
            &[]
        )),
        "AttributeError: 'NoneType' object has no attribute 'get'"
    );
}

/// The judgment holds each record to the catalog's shape rule before it reads the record's `id` or
/// `invariant`: a record the rule fails is refused with the rule's sentence under the name the
/// catalog's own judgment gives it, and its invariant is compared with no base text.
#[test]
fn a_record_of_the_wrong_shape_is_refused_with_the_shape_rule_s_sentence_and_not_compared() {
    let sound = record("sound", "NEW");
    let tests = sound
        .replace("sound", "tests-text")
        .replace(r#"["unit::one"]"#, r#""unit::one""#);
    let bare = sound
        .replace("sound", "bare-lane")
        .replace(r#"["unit::one"]"#, "[]");
    let smoke = bare
        .replace("bare-lane", "smoke")
        .replace("workspace", "fuzz");
    let head = format!(
        r#"{{"records": [{sound}, {{"id": "few", "invariant": "NEW"}}, {tests}, "text",
            {{"id": 7, "invariant": "NEW"}}, {{"invariant": "NEW"}}, {bare}, {smoke}]}}"#
    );
    let head = json::parse(&head).unwrap();
    let old = || Value::String("old".into());
    let invariants: HashMap<Text, Value> = ["sound", "few", "tests-text", "bare-lane", "smoke"]
        .into_iter()
        .map(|id| (Text::from(id), old()))
        .collect();
    let (rows, held) = (files(&[]), HashSet::new());
    let fuzz = [Text::from("fuzz")];
    let (refusals, changes) = contract_judgment(&head, &rows, &invariants, &held, &fuzz).unwrap();
    let changed: Vec<String> = changes
        .iter()
        .map(|change| change.record.to_string())
        .collect();
    assert_eq!(changed, ["sound", "smoke"]);
    let text = "id, property, transition, invariant and job need text";
    let refused = |code: &'static str, record: &str, reason: &str| {
        (code, record.to_owned(), reason.to_owned())
    };
    let differs = |id: &str| {
        let words = "differs from the base's, and no contract-change row that the base lacks names the record: add one under verification/intake/ whose property_action holds the record's id as its reference or whose changed text holds it";
        refused(
            "contract-change",
            &format!(r#""{id}""#),
            &format!("the invariant of {id} {words}"),
        )
    };
    assert_eq!(
        said(&refusals),
        [
            differs("sound"),
            refused("malformed-record", r#""few""#, NEEDS_FIELDS),
            refused(
                "malformed-record",
                r#""tests-text""#,
                "tests must be a list of names"
            ),
            refused("malformed-record", "3", NEEDS_FIELDS),
            refused("malformed-record", "7", NEEDS_FIELDS),
            refused("malformed-record", "null", NEEDS_FIELDS),
            refused(
                "malformed-record",
                r#""bare-lane""#,
                "needs a test or a control"
            ),
            differs("smoke"),
        ]
    );
    // A record of a lane outside the caller's fuzz lanes needs a test or a control.
    let (refusals, changes) = contract_judgment(&head, &rows, &invariants, &held, &[]).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        said(&refusals)[7],
        refused(
            "malformed-record",
            r#""smoke""#,
            "needs a test or a control"
        )
    );
    let id = sound.replace(r#""id": "sound""#, r#""id": 7"#);
    let head = json::parse(&format!(r#"{{"records": [{id}]}}"#)).unwrap();
    let (refusals, changes) = contract_judgment(&head, &rows, &invariants, &held, &fuzz).unwrap();
    assert!(changes.is_empty());
    assert_eq!(said(&refusals), [refused("malformed-record", "7", text)]);
}

#[test]
fn no_base_compares_nothing_and_says_so() {
    let compared = contract_command(
        Path::new("/nonexistent"),
        &Value::Null,
        None,
        &Environ::new(),
        &[],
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
fn the_comparison_credits_the_rows_it_is_given_and_reads_no_register_file() {
    let first = catalog(&[("moved", "two")]);
    let scratch = repository("contract-one-read", &[(CATALOG, first.as_bytes())]);
    let top = &scratch.0;
    commit(top, "base");
    git(top, &["branch", "--quiet", "side"]);
    let now = catalog(&[("moved", "TWO")]);
    let named = r#"{"id": "named", "kind": "contract-change", "changed": "moved"}"#;
    write(top, CATALOG, &now);
    write(top, "verification/intake/named.json", named);
    commit(top, "head");
    let head = json::parse(&now).unwrap();
    let compare = |rows: &Files| {
        let base = Some(OsStr::new("side"));
        let compared =
            super::contract::contract_command(top, &head, base, &environ(), &[], rows).unwrap();
        (
            records(&compared.refusals),
            json::line(compared.extra.get("contract_changes").unwrap()),
        )
    };
    assert_eq!(
        compare(&files(&[])),
        (
            vec![r#""moved""#.to_owned()],
            r#"[{"record": "moved", "rows": []}]"#.to_owned()
        ),
        "a comparison handed no row credits none, though the register's directory holds one that names the record"
    );
    assert_eq!(
        compare(&files(&[("given", named)])),
        (
            Vec::new(),
            r#"[{"record": "moved", "rows": ["given"]}]"#.to_owned()
        ),
        "a comparison credits the row it is handed, under the name it is handed"
    );
    fs::remove_dir_all(top.join("verification/intake")).unwrap();
    assert_eq!(
        compare(&files(&[("given", named)])).0,
        Vec::<String>::new(),
        "a comparison handed its rows reads no register directory"
    );
}

/// Changes to labels or wire rows in `REPORT` or `STATUS` require `schema > base.schema`.
#[test]
fn a_label_or_a_wire_row_that_differs_from_the_base_s_takes_a_higher_schema() {
    let first = r#"{"schema": 12, "labels": {"reason": ["busy"]}, "label_first_code": {"reason": 0}, "wire": {"order": "a sentence", "part": [["zone", 2]]}}"#;
    let label = first.replace(r#""busy""#, r#""busy", "owner-ended""#);
    let added = r#"+labels.reason[1] "owner-ended""#;
    let shifted = "-label_first_code.reason[0] 0 +label_first_code.reason[0] 1";
    let narrowed = r#"-wire.part[0] ["zone", 2]"#;
    let records = catalog(&[]);
    for name in [REPORT, STATUS] {
        let scratch = repository("contract-schema", &[(CATALOG, records.as_bytes())]);
        commit(&scratch.0, "no contract");
        let refused = |text: &str| {
            write(&scratch.0, name, text);
            let (head, base) = (json::parse(&records).unwrap(), Some(OsStr::new("HEAD")));
            let compared = contract_command(&scratch.0, &head, base, &environ(), &[]).unwrap();
            let [refusal] = &compared.refusals[..] else {
                return "passes".to_owned();
            };
            refusal.reason.to_string()
        };
        assert_eq!(refused(first), "passes", "{name}: the base lacks it");
        commit(&scratch.0, "the contract");
        for (text, schema, rows) in [
            (label.clone(), 12, added),
            (label.replace("12", "11"), 11, added),
            (first.replace(": 0", ": 1"), 12, shifted),
            (first.replace(r#"["zone", 2]"#, ""), 12, narrowed),
        ] {
            let reason = format!(
                "states schema {schema}, no number above the base's 12, and differs in {rows}"
            );
            assert_eq!(refused(&text), format!("{name} {reason}"));
        }
        for text in [
            label.replace("12", "13"),
            first.replace("a sentence", "another"),
        ] {
            assert_eq!(refused(&text), "passes", "{text}");
        }
    }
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
    let compare =
        || contract_command(top, &head, Some(OsStr::new("side")), &environ(), &[]).unwrap();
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

/// The base's read holds each record of the base's catalog to the shape rule before it reads the
/// record's `id` or `invariant`, so a base with a record of another shape is an unreadable base.
#[test]
fn a_base_record_of_the_wrong_shape_is_a_crash_with_the_shape_rule_s_sentence() {
    let sound = record("moved", "one");
    let tests = sound.replace(r#"["unit::one"]"#, r#""unit::one""#);
    let few = r#"{"id": "few", "invariant": "one"}"#;
    let scratch = repository(
        "contract-shape",
        &[(
            CATALOG,
            format!(r#"{{"records": [{sound}, {few}]}}"#).as_bytes(),
        )],
    );
    let top = &scratch.0;
    let lacking = commit(top, "lacking");
    write(top, CATALOG, &format!(r#"{{"records": [{tests}]}}"#));
    let text = commit(top, "text");
    write(top, CATALOG, &format!(r#"{{"records": [{sound}, 7]}}"#));
    let number = commit(top, "number");
    write(top, CATALOG, &catalog(&[("moved", "TWO")]));
    commit(top, "head");
    let read = |base: &str| base_contract(top, OsStr::new(base), &environ());
    let unreadable = |commit: &str, record: &str, reason: &str| {
        format!("Crash: unreadable {CATALOG} at {commit}: record {record}: {reason}")
    };
    assert_eq!(
        crash(read(&lacking)),
        unreadable(&lacking, "'few'", NEEDS_FIELDS)
    );
    assert_eq!(
        crash(read(&text)),
        unreadable(&text, "'moved'", "tests must be a list of names")
    );
    assert_eq!(crash(read(&number)), unreadable(&number, "1", NEEDS_FIELDS));
    // The command carries the base's crash and judges nothing against that base.
    let head = json::parse(&catalog(&[("moved", "TWO")])).unwrap();
    let compared = contract_command(top, &head, Some(OsStr::new(&lacking)), &environ(), &[]);
    assert_eq!(crash(compared), unreadable(&lacking, "'few'", NEEDS_FIELDS));
}

/// The inventory text of a commit: each lane of `fuzz` as a fuzz lane and each of `tests` as a
/// qualified test lane.
fn lanes(fuzz: &[&str], tests: &[&str]) -> String {
    let fuzz = fuzz
        .iter()
        .map(|lane| format!(r#""{lane}": {{"rows": []}}"#));
    let tests = tests
        .iter()
        .map(|lane| format!(r#""{lane}": {{"target": "unit", "rows": []}}"#));
    let lanes: Vec<String> = fuzz.chain(tests).collect();
    format!(r#"{{"qualified": {{{}}}}}"#, lanes.join(", "))
}

/// A record of the job `lane` with no test and no control, which the shape rule admits for a fuzz
/// lane alone.
fn bare(id: &str, invariant: &str, lane: &str) -> String {
    record(id, invariant)
        .replace(r#"["unit::one"]"#, "[]")
        .replace("workspace", lane)
}

/// The base's records are judged under the fuzz lanes of the base's own inventory. A tree that
/// retires or renames a fuzz lane leaves the base's record of that lane, which holds no test and no
/// control, readable: an unchanged invariant compares clean and a changed one needs its row.
#[test]
fn a_base_record_of_a_fuzz_lane_the_tree_retired_is_read_under_the_base_s_own_lanes() {
    let old = format!(
        r#"{{"records": [{}, {}]}}"#,
        record("kept", "one"),
        bare("smoke", "two", "fuzz-old")
    );
    let scratch = repository(
        "contract-lanes",
        &[
            (CATALOG, old.as_bytes()),
            (INVENTORY, lanes(&["fuzz-old"], &["search"]).as_bytes()),
        ],
    );
    let top = &scratch.0;
    let base = commit(top, "base");
    let read = |base: &str| base_contract(top, OsStr::new(base), &environ());
    let invariant = |text: &str| Value::String(text.into());
    let both: HashMap<Text, Value> = [
        (Text::from("kept"), invariant("one")),
        (Text::from("smoke"), invariant("two")),
    ]
    .into();

    // The tree retires the lane and its record.
    write(top, INVENTORY, &lanes(&[], &["search"]));
    write(top, CATALOG, &catalog(&[("kept", "one")]));
    commit(top, "retired");
    assert_eq!(read(&base).unwrap().invariants, both);
    let head = json::parse(&catalog(&[("kept", "one")])).unwrap();
    let compared = contract_command(top, &head, Some(OsStr::new(&base)), &environ(), &[]).unwrap();
    assert!(
        compared.refusals.is_empty(),
        "{:?}",
        said(&compared.refusals)
    );
    assert_eq!(
        json::line(&Value::Object(compared.extra)),
        format!(r#"{{"contract_base": "{base}", "contract_changes": []}}"#)
    );

    // The tree renames the lane: the record keeps its id under the new job.
    let renamed = |invariant: &str| {
        format!(
            r#"{{"records": [{}, {}]}}"#,
            record("kept", "one"),
            bare("smoke", invariant, "fuzz-new")
        )
    };
    write(top, INVENTORY, &lanes(&["fuzz-new"], &["search"]));
    write(top, CATALOG, &renamed("two"));
    commit(top, "renamed");
    let fuzz = [Text::from("fuzz-new")];
    let compare = |head: &str| {
        let head = json::parse(head).unwrap();
        contract_command(top, &head, Some(OsStr::new(&base)), &environ(), &fuzz).unwrap()
    };
    assert!(compare(&renamed("two")).refusals.is_empty());
    assert_eq!(records(&compare(&renamed("TWO")).refusals), [r#""smoke""#]);
    // The caller's lanes are the tree's: without them the tree's own record is refused.
    let head = json::parse(&renamed("two")).unwrap();
    let laneless = contract_command(top, &head, Some(OsStr::new(&base)), &environ(), &[]).unwrap();
    let needs = "needs a test or a control".to_owned();
    assert_eq!(
        said(&laneless.refusals),
        [("malformed-record", r#""smoke""#.to_owned(), needs)]
    );

    // A base lends its records the lanes its own inventory declares as fuzz lanes, and no other:
    // a lane the base holds as a test lane, a lane only the tree declares, and every lane of a
    // base without an inventory leave such a record a crash.
    let needs = |commit: &str| {
        format!(
            "Crash: unreadable {CATALOG} at {commit}: record 'smoke': needs a test or a control"
        )
    };
    write(top, INVENTORY, &lanes(&[], &["search", "fuzz-old"]));
    write(top, CATALOG, &old);
    let targeted = commit(top, "targeted");
    assert_eq!(crash(read(&targeted)), needs(&targeted));
    write(top, INVENTORY, &lanes(&["fuzz-new"], &["search"]));
    let foreign = commit(top, "foreign");
    assert_eq!(crash(read(&foreign)), needs(&foreign));
    fs::remove_file(top.join(INVENTORY)).unwrap();
    let absent = commit(top, "absent");
    assert_eq!(crash(read(&absent)), needs(&absent));
    // The base commit's inventory governs lane classification during comparison.
    write(top, INVENTORY, &lanes(&["fuzz-old"], &["search"]));
    commit(top, "current");
    let tree = [Text::from("fuzz-old")];
    let head = json::parse(&old).unwrap();
    for base in [&targeted, &foreign, &absent] {
        assert_eq!(crash(read(base)), needs(base));
        let compared = contract_command(top, &head, Some(OsStr::new(base)), &environ(), &tree);
        assert_eq!(crash(compared), needs(base));
    }
    for (inventory, reason) in [
        ("{", "expected a key at byte 1"),
        (
            r#"{"qualified": {}, "qualified": {}}"#,
            "repeats the member 'qualified'",
        ),
    ] {
        write(top, INVENTORY, inventory);
        let broken = commit(top, "broken");
        assert_eq!(
            crash(read(&broken)),
            format!("Crash: unreadable {INVENTORY} at {broken}: {reason}")
        );
    }
    // An inventory with no map of lanes declares no fuzz lane, and a base without a catalog reads
    // no inventory.
    write(top, INVENTORY, r#"{"qualified": []}"#);
    let listed = commit(top, "listed");
    assert_eq!(crash(read(&listed)), needs(&listed));
    write(top, CATALOG, &catalog(&[("kept", "one")]));
    let plain = commit(top, "plain");
    assert_eq!(read(&plain).unwrap().invariants.len(), 1);
    fs::remove_file(top.join(CATALOG)).unwrap();
    write(top, INVENTORY, "{");
    let bare_tree = commit(top, "no catalog");
    assert!(read(&bare_tree).unwrap().invariants.is_empty());
}

/// A `records` object or text holds no record: each key or code point is an item the shape rule
/// fails. The tree's judgment refuses each one, and a base with one is an unreadable base. An
/// empty object, an empty text and an empty list hold no item.
#[test]
fn a_records_object_or_text_is_refused_item_by_item_and_is_no_empty_catalog() {
    let (rows, held, invariants) = (files(&[]), HashSet::new(), HashMap::new());
    let refused = |place: &str| {
        (
            "malformed-record",
            place.to_owned(),
            NEEDS_FIELDS.to_owned(),
        )
    };
    for records in [r#"{"kept": 1, "moved": 2}"#, r#""é𝄞""#] {
        let head = json::parse(&format!(r#"{{"records": {records}}}"#)).unwrap();
        let (refusals, changes) = contract_judgment(&head, &rows, &invariants, &held, &[]).unwrap();
        assert!(changes.is_empty(), "{records}");
        assert_eq!(said(&refusals), [refused("0"), refused("1")], "{records}");
    }
    let scratch = repository(
        "contract-keyed",
        &[(CATALOG, br#"{"records": {"kept": {"id": "kept"}}}"#)],
    );
    let top = &scratch.0;
    let object = commit(top, "object");
    write(top, CATALOG, r#"{"records": "é𝄞"}"#);
    let text = commit(top, "text");
    let mut empty = Vec::new();
    for records in ["{}", r#""""#, "[]"] {
        write(top, CATALOG, &format!(r#"{{"records": {records}}}"#));
        empty.push(commit(top, records));
    }
    write(top, CATALOG, &catalog(&[("kept", "NEW")]));
    commit(top, "head");
    let read = |base: &str| base_contract(top, OsStr::new(base), &environ());
    for base in [&object, &text] {
        assert_eq!(
            crash(read(base)),
            format!("Crash: unreadable {CATALOG} at {base}: record 0: {NEEDS_FIELDS}")
        );
    }
    for base in &empty {
        assert!(read(base).unwrap().invariants.is_empty(), "{base}");
    }
    // The command carries the crash, so the tree's changed record is compared with no such base.
    let head = json::parse(&catalog(&[("kept", "NEW")])).unwrap();
    let compared = contract_command(top, &head, Some(OsStr::new(&object)), &environ(), &[]);
    assert_eq!(
        crash(compared),
        format!("Crash: unreadable {CATALOG} at {object}: record 0: {NEEDS_FIELDS}")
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

/// The base is read from no repository above the checkout where the directory above the
/// checkout holds a colon, which the variable that ends Git's search cannot state. A checkout
/// there with no repository of its own, inside a repository that holds a commit, ends the read
/// with the crash that names the directory. A read that left the search open there would
/// resolve the base in the enclosing repository and return its contract.
#[test]
fn the_base_is_read_from_no_repository_above_a_checkout_below_a_directory_with_a_colon() {
    let scratch = Scratch::new("contract-colon");
    let above = scratch.0.join("a:b");
    let top = above.join("checkout");
    write(&top, CATALOG, &catalog(&[("a", "one")]));
    git(&above, &["init", "--quiet"]);
    commit(&above, "the enclosing repository's commit");
    let read = crash(base_contract(&top, OsStr::new("HEAD"), &environ()));
    assert!(read.contains("holds a colon"), "{read}");
}

/// The base is read by its stored objects, whatever the caller's replacement references say: a
/// `refs/replace` entry of the caller's repository stands in for no commit of the base. The
/// base's catalog and register are read as the repository stores them, and the history that
/// `HEAD` shares with a base is the stored one, whatever the caller's environment holds under
/// the variable that turns replacement off. Read through the entry, the base would hold the
/// stand-in's invariant and row, and a commit behind the base would share no history with
/// `HEAD`.
#[test]
fn the_base_is_read_as_the_repository_stores_it_whatever_replace_ref_it_holds() {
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
    let replaced = git(top, &["show", "--no-patch", "--format=%s", &base]).stdout;
    let read_through = replaced.trim_ascii() == b"stand-in";
    assert!(read_through, "the repository reads the entry");
    for value in [None, Some("1"), Some("0")] {
        let mut environ = environ();
        if let Some(value) = value {
            set(&mut environ, "GIT_NO_REPLACE_OBJECTS", value.into());
        }
        let read = base_contract(top, OsStr::new(&base), &environ).unwrap();
        assert_eq!(read.commit, Text::from(base.as_str()), "{value:?}");
        assert_eq!(
            read.invariants.get(&Text::from("a")),
            Some(&Value::String("one".into())),
            "{value:?}"
        );
        assert_eq!(read.rows, HashSet::new(), "{value:?}");
        // Through the entry the ancestry of `HEAD` would end at the stand-in, a root commit.
        let read = base_contract(top, OsStr::new(&root), &environ).unwrap();
        assert_eq!(read.commit, Text::from(root.as_str()), "{value:?}");
    }
}

/// The history that `HEAD` shares with a base is the one that the commits store, whatever graft
/// file the caller's repository holds or the caller's environment names. The graft gives the
/// head the root as its parent in the place of the base, so a Git that reads the file takes
/// the root as the merge base, and the base's catalog, with the invariant the head changed,
/// would be compared with nothing.
#[test]
fn the_merge_base_follows_each_commit_s_stored_parents_whatever_graft_file_the_caller_holds() {
    let scratch = repository(
        "contract-graft",
        &[(CATALOG, catalog(&[("a", "one")]).as_bytes())],
    );
    let top = &scratch.0;
    let root = commit(top, "root");
    write(top, CATALOG, &catalog(&[("a", "two")]));
    let base = commit(top, "base");
    let head = commit(top, "head");
    let graft = format!("{head} {root}\n");
    let parent_of_head = |environ: &Environ| {
        let asked = ["rev-parse", "--verify", "--quiet", "HEAD^"];
        let printed = super::contract::git_read(top, environ, &asked.map(OsStr::new));
        String::from_utf8(printed.unwrap().unwrap()).unwrap()
    };
    // The file of the repository's own, and a file that the caller's environment names.
    let named = top.join("grafts-of-the-caller");
    let mut pointed = environ();
    set(&mut pointed, "GIT_GRAFT_FILE", named.clone().into());
    for (file, environ) in [(top.join(".git/info/grafts"), environ()), (named, pointed)] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, &graft).unwrap();
        let mut given = vec!["-C", top.to_str().unwrap()];
        given.extend(["rev-parse", "--verify", "--quiet", "HEAD^"]);
        let read_through = starts_git(&environ, &given);
        assert_eq!(read_through.trim(), root, "the repository reads the file");
        assert_eq!(parent_of_head(&environ).trim(), base, "{}", file.display());
        let read = base_contract(top, OsStr::new(&base), &environ).unwrap();
        assert_eq!(read.commit, Text::from(base.as_str()), "{}", file.display());
        assert_eq!(
            read.invariants.get(&Text::from("a")),
            Some(&Value::String("two".into())),
            "{}",
            file.display()
        );
        fs::remove_file(&file).unwrap();
    }
}

/// A Git child of the shared start writes no trace to a target that the caller's Git
/// configuration names: with no variable of the second tracing in the environment, and with
/// one that is set and empty, under which Git keeps the configuration's target, the child
/// leaves no file there. A target that the caller's environment names stays the caller's: the
/// child writes its events to that file. A Git started outside the shared start writes the
/// configured target's file, so the configuration is one that Git reads.
#[test]
fn a_trace_target_of_the_caller_s_configuration_writes_no_trace_of_a_git_child() {
    let scratch = repository("contract-trace", &[(CATALOG, catalog(&[]).as_bytes())]);
    let top = &scratch.0;
    commit(top, "root");
    let (configured, named) = (top.join("configured.json"), top.join("named.json"));
    let global = top.join("global-configuration");
    let target = format!("[trace2]\n\teventTarget = {}\n", configured.display());
    fs::write(&global, target).unwrap();
    let mut plain = environ();
    set(&mut plain, "GIT_CONFIG_GLOBAL", global.into());
    let asked = ["rev-parse", "--verify", "--quiet", "HEAD"];
    let mut given = vec!["-C", top.to_str().unwrap()];
    given.extend(asked);
    starts_git(&plain, &given);
    assert!(configured.is_file(), "Git reads the configured target");
    fs::remove_file(&configured).unwrap();
    let mut empty = plain.clone();
    set(&mut empty, "GIT_TRACE2_EVENT", "".into());
    for (environ, case) in [(&plain, "no variable"), (&empty, "an empty variable")] {
        let read = super::contract::git_read(top, environ, &asked.map(OsStr::new));
        assert!(read.unwrap().is_some(), "{case}");
        assert!(!configured.exists(), "{case}");
    }
    let mut pointed = plain.clone();
    set(&mut pointed, "GIT_TRACE2_EVENT", named.clone().into());
    let read = super::contract::git_read(top, &pointed, &asked.map(OsStr::new));
    assert!(read.unwrap().is_some());
    assert!(
        named.is_file(),
        "a target of the caller's environment is the caller's"
    );
    assert!(!configured.exists());
}

/// `starts_git` is the standard output of `git <words>` in `environ` as Git itself runs,
/// outside the verifier's shared start.
fn starts_git(environ: &Environ, words: &[&str]) -> String {
    let mut git = std::process::Command::new("git");
    git.args(words).env_clear();
    git.envs(environ.iter().map(|(name, value)| (name, value)));
    let ran = git.output().expect("git starts");
    String::from_utf8(ran.stdout).expect("git prints UTF-8")
}

/// `base_contract` rejects symlinks at `INVENTORY` or `CATALOG` even when their target text is
/// valid file content.
#[test]
fn a_base_file_that_is_a_link_is_an_unreadable_base() {
    let old = format!(
        r#"{{"records": [{}, {}]}}"#,
        record("kept", "one"),
        bare("smoke", "two", "fuzz-old")
    );
    let declared = lanes(&["fuzz-old"], &["search"]);
    let scratch = repository(
        "contract-link",
        &[(CATALOG, old.as_bytes()), (INVENTORY, declared.as_bytes())],
    );
    let top = &scratch.0;
    let bin = Scratch::new("contract-link-bin");
    let log = bin.0.join("git.log");
    let logged = stand_in(&bin.0, &log, "");
    let read = |base: &str| base_contract(top, OsStr::new(base), &logged);
    let unread = |commit: &str, name: &str| {
        let link = blob_id(top, commit, name);
        let started = starts(&log);
        fs::remove_file(&log).unwrap();
        started.iter().all(|start| !start.contains(&link))
    };
    let mode = |commit: &str, name: &str| {
        let listed = git(top, &["ls-tree", commit, "--", name]).stdout;
        String::from_utf8(listed).unwrap()[..6].to_owned()
    };
    let regular = commit(top, "regular");
    assert_eq!(read(&regular).unwrap().invariants.len(), 2);
    assert!(!unread(&regular, INVENTORY));
    let run = fs::Permissions::from_mode(0o755);
    fs::set_permissions(top.join(INVENTORY), run).unwrap();
    let executable = commit(top, "executable");
    assert_eq!(mode(&executable, INVENTORY), "100755");
    assert_eq!(read(&executable).unwrap().invariants.len(), 2);

    fs::remove_file(top.join(INVENTORY)).unwrap();
    symlink(&declared, top.join(INVENTORY)).unwrap();
    let linked = commit(top, "linked inventory");
    assert_eq!(mode(&linked, INVENTORY), "120000");
    fs::remove_file(&log).unwrap();
    assert_eq!(
        crash(read(&linked)),
        format!("Crash: unreadable {INVENTORY} at {linked}: it is no regular file")
    );
    assert!(unread(&linked, INVENTORY));

    fs::remove_file(top.join(INVENTORY)).unwrap();
    write(top, INVENTORY, &declared);
    fs::remove_file(top.join(CATALOG)).unwrap();
    symlink(r#"{"records": []}"#, top.join(CATALOG)).unwrap();
    let hollow = commit(top, "linked catalog");
    assert_eq!(mode(&hollow, CATALOG), "120000");
    assert_eq!(
        crash(read(&hollow)),
        format!("Crash: unreadable {CATALOG} at {hollow}: it is no regular file")
    );
    assert!(unread(&hollow, CATALOG));
}

/// `base_contract` runs `git cat-file` for a file only when the tree lists it at [`READ_LIMIT`]
/// bytes or fewer.
#[test]
fn a_base_file_listed_past_the_read_limit_is_refused_ahead_of_its_read() {
    let scratch = repository(
        "contract-size",
        &[
            (CATALOG, catalog(&[("kept", "one")]).as_bytes()),
            (INVENTORY, lanes(&[], &["search"]).as_bytes()),
        ],
    );
    let top = &scratch.0;
    let base = commit(top, "base");
    let words = ["ls-tree", "-z", "-l", "--full-tree", &base, "--"];
    let listing = git(top, &[&words[..], &[CATALOG, INVENTORY]].concat()).stdout;
    let listing = String::from_utf8(listing).unwrap();
    let bin = Scratch::new("contract-size-bin");
    let (log, listed) = (bin.0.join("git.log"), bin.0.join("listing"));
    let answer = format!(
        "'ls-tree -z -l '*) exec /usr/bin/cat {};;",
        shell_word(&listed)
    );
    let environ = stand_in(&bin.0, &log, &answer);
    let read = |name: &str, size: &str| {
        let sized = |record: &str| {
            let (entry, path) = record.split_once('\t').unwrap();
            let fields: Vec<&str> = entry.split_whitespace().collect();
            let size = if path == name { size } else { fields[3] };
            format!("{} {} {} {size}\t{path}\0", fields[0], fields[1], fields[2])
        };
        let records: String = listing.split_terminator('\0').map(sized).collect();
        fs::write(&listed, records).unwrap();
        let read = base_contract(top, OsStr::new(&base), &environ);
        let started = starts(&log);
        fs::remove_file(&log).unwrap();
        (read, started)
    };
    let reads = |names: &[&str]| {
        let mut expected = vec![
            format!("rev-parse --verify --quiet --end-of-options {base}^{{commit}}"),
            format!("merge-base {base} HEAD"),
            format!("ls-tree -z -l --full-tree {base} -- {CATALOG} {INVENTORY} {REPORT} {STATUS}"),
            format!("ls-tree -z --full-tree --name-only {base} -- verification/intake/"),
        ];
        for name in names {
            let id = blob_id(top, &base, name);
            let path = format!("{base}:{name}");
            expected.push(format!(
                "rev-parse --verify --quiet --end-of-options {path}"
            ));
            expected.push(format!("cat-file -t {id}"));
            expected.push(format!("cat-file blob {id}"));
        }
        expected
    };
    let unreadable =
        |name: &str, reason: &str| format!("Crash: unreadable {name} at {base}: {reason}");
    let over = format!("it holds more than {READ_LIMIT} bytes");
    let (limit, past) = (READ_LIMIT.to_string(), (READ_LIMIT + 1).to_string());

    let (whole, started) = read("", "");
    assert_eq!(whole.unwrap().invariants.len(), 1);
    assert_eq!(started, reads(&[CATALOG, INVENTORY]));
    let (bounded, started) = read(INVENTORY, &limit);
    assert_eq!(bounded.unwrap().invariants.len(), 1);
    assert_eq!(started, reads(&[CATALOG, INVENTORY]));

    let (refused, started) = read(INVENTORY, &past);
    assert_eq!(crash(refused), unreadable(INVENTORY, &over));
    assert_eq!(started, reads(&[CATALOG]));
    let (refused, started) = read(CATALOG, &past);
    assert_eq!(crash(refused), unreadable(CATALOG, &over));
    assert_eq!(started, reads(&[]));
    let (refused, started) = read(INVENTORY, "BAD");
    let sizeless = "its entry in the tree lists no size";
    assert_eq!(crash(refused), unreadable(INVENTORY, sizeless));
    assert_eq!(started, reads(&[CATALOG]));
}

#[test]
fn a_base_file_is_read_only_as_the_one_blob_its_path_names() {
    let scratch = repository(
        "contract-bound",
        &[
            (CATALOG, catalog(&[("kept", "one")]).as_bytes()),
            (INVENTORY, lanes(&[], &["search"]).as_bytes()),
        ],
    );
    let top = &scratch.0;
    let base = commit(top, "base");
    let (held, declared) = (blob_id(top, &base, CATALOG), blob_id(top, &base, INVENTORY));
    let author = ["-c", "user.name=case", "-c", "user.email=case@example.com"];
    let tagging = ["tag", "-a", "-m", "note", "tagged", declared.as_str()];
    git(top, &[&author[..], &tagging[..]].concat());
    let tag = String::from_utf8(git(top, &["rev-parse", "tagged"]).stdout).unwrap();
    let tag = tag.trim();
    let bin = Scratch::new("contract-bound-bin");
    let (log, listed, named) = (
        bin.0.join("git.log"),
        bin.0.join("listing"),
        bin.0.join("named"),
    );
    let path = format!("rev-parse --verify --quiet --end-of-options {base}:{INVENTORY}");
    let answers = format!(
        "'ls-tree -z -l '*) exec /usr/bin/cat {};;\n{}) if [ -s {named} ]; then exec /usr/bin/cat {named}; fi;;",
        shell_word(&listed),
        shell_word(&path),
        named = shell_word(&named),
    );
    let environ = stand_in(&bin.0, &log, &answers);
    let record = |id: &str, name: &str| format!("100644 blob {id} 9\t{name}\0");
    let read = |inventory: &[&str], answer: &str| {
        let entries = inventory.iter().map(|id| record(id, INVENTORY));
        let listing: String = [record(&held, CATALOG)]
            .into_iter()
            .chain(entries)
            .collect();
        fs::write(&listed, listing).unwrap();
        fs::write(&named, answer).unwrap();
        let read = base_contract(top, OsStr::new(&base), &environ);
        let started = starts(&log);
        fs::remove_file(&log).unwrap();
        (read, started)
    };
    let unreadable = |reason: &str| format!("Crash: unreadable {INVENTORY} at {base}: {reason}");

    let (sound, started) = read(&[&declared], "");
    assert_eq!(sound.unwrap().invariants.len(), 1);
    assert_eq!(started.last(), Some(&format!("cat-file blob {declared}")));

    let (twice, started) = read(&[&declared, &declared], "");
    assert_eq!(crash(twice), unreadable("the tree lists it twice"));
    assert!(!started.contains(&path), "{started:?}");

    let (other, started) = read(&[&held], "");
    let reason = "its path names another object than its listed entry";
    assert_eq!(crash(other), unreadable(reason));
    assert_eq!(started.last(), Some(&path));

    let (tagged, started) = read(&[tag], tag);
    assert_eq!(crash(tagged), unreadable("its listed object is no blob"));
    assert_eq!(started.last(), Some(&format!("cat-file -t {tag}")));
}

#[test]
fn a_failed_read_of_the_base_s_inventory_is_a_crash_where_an_absent_inventory_reads() {
    let scratch = repository(
        "contract-failed",
        &[
            (CATALOG, catalog(&[("kept", "one")]).as_bytes()),
            (INVENTORY, lanes(&[], &["search"]).as_bytes()),
        ],
    );
    let top = &scratch.0;
    let held = commit(top, "held");
    fs::remove_file(top.join(INVENTORY)).unwrap();
    let absent = commit(top, "absent");
    let bin = Scratch::new("contract-failed-bin");
    let log = bin.0.join("git.log");
    let inventory = blob_id(top, &held, INVENTORY);
    let failing = stand_in(
        &bin.0,
        &log,
        &format!("'cat-file blob {inventory}') exit 1;;"),
    );
    let read = |base: &str, environ: &Environ| base_contract(top, OsStr::new(base), environ);
    assert_eq!(read(&held, &environ()).unwrap().invariants.len(), 1);
    assert_eq!(
        crash(read(&held, &failing)),
        format!("Crash: unreadable {INVENTORY} at {held}")
    );
    assert!(starts(&log).contains(&format!("cat-file blob {inventory}")));
    assert_eq!(read(&absent, &failing).unwrap().invariants.len(), 1);
}

/// A valid catalog of the base whose parse finds no room is a crash that names the file, the
/// base's commit and the reservation: under the thread's limit the reader is refused the one
/// reservation of the catalog's wide array, and with the limit lifted the same base is read.
/// The control is a base catalog that is no JSON ahead of its wide array, which is the crash
/// of its own fault under the limit, on no refused request, and without it. The base's crash
/// names the file, the commit and the parser's reservation, so that part rejects a split form
/// that words a refused reservation as a file that is no document, or that leaves the
/// reservation out of its sentence. The command passes
/// the register's fault on as well: a valid row of the working tree whose parse finds no room
/// ends the comparison as the crash of that entry, where the command's sink drops a refusal,
/// and with the limit lifted the same tree is compared and refused for nothing.
#[test]
fn a_base_catalog_or_a_register_row_whose_parse_finds_no_room_is_a_crash_of_the_command() {
    let widened = |first: &str| {
        format!(
            r#"{{"records": [{}], "samples": {}}}"#,
            record("kept", "one"),
            wide(first, "0")
        )
    };
    let scratch = repository("contract-no-room", &[(CATALOG, widened("0").as_bytes())]);
    let top = &scratch.0;
    let held = commit(top, "held");
    write(top, CATALOG, &widened("NaN"));
    let no_json = commit(top, "no json");
    let read = |base: &str| {
        let base = base_contract(top, OsStr::new(base), &environ());
        base.map(|base| base.invariants.len())
            .map_err(|fault| fault.to_string())
    };
    let fault = format!(
        "Crash: unreadable {CATALOG} at {held}: {}",
        no_room(&widened("0"))
    );
    assert_eq!(refusals(|| limited(ROOM, || read(&held))), (Err(fault), 1));
    assert_eq!(read(&held), Ok(1));
    let blamed = Err(format!(
        "Crash: unreadable {CATALOG} at {no_json}: holds NaN, which is no JSON value"
    ));
    let under = refusals(|| limited(ROOM, || read(&no_json)));
    assert_eq!(under, (blamed.clone(), 0));
    assert_eq!(read(&no_json), blamed);

    let narrow = catalog(&[("kept", "one")]);
    write(top, CATALOG, &narrow);
    let base = commit(top, "narrow");
    let row = format!(
        r#"{{"id": "wide", "kind": "contract-change", "changed": "kept", "samples": {}}}"#,
        wide("0", "0")
    );
    write(top, "verification/intake/wide.json", &row);
    let head = json::parse(&narrow).unwrap();
    let compare = || {
        let compared = contract_command(top, &head, Some(OsStr::new(&base)), &environ(), &[]);
        compared
            .map(|compared| compared.refusals.len())
            .map_err(|fault| fault.to_string())
    };
    let fault = format!(
        "Crash: unreadable register entry wide.json: {}",
        no_room(&row)
    );
    assert_eq!(refusals(|| limited(ROOM, compare)), (Err(fault), 1));
    assert_eq!(compare(), Ok(0));
}

/// The comparison passes on the fault of a register row that the read buffer finds no room
/// for, also where no invariant changed, so that no row is asked for: the row is valid and
/// stands padded to twice the thread's limit, and the buffer is refused the one reservation
/// past that limit. The command's sink drops a refusal, so a scan that words the refused
/// reservation as the row's own fault ends this comparison with no refusal and no fault. With
/// the limit lifted the same tree is compared and refused for nothing.
#[test]
fn a_register_row_the_read_buffer_finds_no_room_for_is_a_crash_where_no_invariant_changed() {
    let narrow = catalog(&[("kept", "one")]);
    let scratch = repository("contract-buffer-no-room", &[(CATALOG, narrow.as_bytes())]);
    let top = &scratch.0;
    let base = commit(top, "narrow");
    let row = padded(r#"{"id": "wide", "kind": "contract-change", "changed": "kept"}"#);
    write(top, "verification/intake/wide.json", &row);
    let head = json::parse(&narrow).unwrap();
    let compare = || {
        let compared = contract_command(top, &head, Some(OsStr::new(&base)), &environ(), &[]);
        compared
            .map(|compared| compared.refusals.len())
            .map_err(|fault| fault.to_string())
    };
    let fault = format!("Crash: unreadable register entry wide.json: {BUFFER_NO_ROOM}");
    assert_eq!(refusals(|| limited(ROOM, compare)), (Err(fault), 1));
    assert_eq!(compare(), Ok(0));
}
