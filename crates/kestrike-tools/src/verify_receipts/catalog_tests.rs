//! These tests exercise the catalog's record checks with small inventory, workflow, and crate
//! fixtures.

use std::fs;

use super::catalog::{Catalog, workflow_jobs};
use super::quint_cases_tests::{case, listing};
use crate::json::{self, Integer, Text, Value};
use crate::paths::tests::Scratch;

const WORKFLOW: &str = "\
name: checks
jobs:
  rust-gate:
    needs: [workspace, asan]
    timeout-minutes: 5
  workspace:
    timeout-minutes: 40
    steps:
      - name: Suite
        run: timeout --kill-after=30s 20m cargo test
      - name: Credit
        if: always()
        run: bash scripts/tool.sh verify-receipts credit --job workspace --evidence evidence
      - name: Evidence
        if: always()
        uses: actions/upload-artifact@v4
        with:
          if-no-files-found: error
  asan:
    timeout-minutes: 15
    steps:
      - run: timeout --kill-after=5s 10m true
  workspace:
    needs: rust-gate
";

#[test]
fn a_job_reads_its_needs_timeout_budget_upload_and_credit_from_its_lines() {
    let jobs = workflow_jobs(WORKFLOW).unwrap();
    let names: Vec<_> = jobs
        .iter()
        .map(|(name, _)| name.to_str().unwrap())
        .collect();
    assert_eq!(names, ["rust-gate", "workspace", "asan"]);
    let (_, gate) = &jobs[0];
    assert_eq!(gate.needs, [Text::from("workspace"), Text::from("asan")]);
    let (_, workspace) = &jobs[1];
    assert_eq!(workspace.needs, [Text::from("rust-gate")]);
    assert_eq!(workspace.timeout, Some(Integer::from(40u64)));
    assert_eq!(workspace.budget, Integer::from(20u64));
    assert!(workspace.upload && workspace.credit);
    let (_, asan) = &jobs[2];
    assert_eq!(asan.budget, Integer::from(10u64));
    assert!(!asan.upload && !asan.credit);
}

#[test]
fn a_credit_step_needs_the_tool_s_name_and_if_always() {
    let unconditional = WORKFLOW.replace(
        "        if: always()\n        run: bash",
        "        run: bash",
    );
    assert!(!workflow_jobs(&unconditional).unwrap()[1].1.credit);
    let script = WORKFLOW.replace(
        "tool.sh verify-receipts credit",
        "verify-receipts.py credit",
    );
    assert!(!workflow_jobs(&script).unwrap()[1].1.credit);
}

#[test]
fn a_workflow_without_its_jobs_line_is_a_value_error() {
    let fault = workflow_jobs("name: checks\n  workspace:\n").unwrap_err();
    assert_eq!(fault.to_string(), "ValueError: 'jobs:' is not in list");
}

const INVENTORY: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {},
  "ordinary": {"k": {"required": {"lib": {"catalog": true, "tests": ["m::t", "m::u"]}},
                      "ignored": {"lib": ["m::skip"]}}}}"#;

const SOURCE: &str =
    "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n\n    fn u() {}\n}\n";

fn judged(catalog: &str) -> Vec<(String, String, String)> {
    judged_under(INVENTORY, SOURCE, catalog)
}

/// `judged_under` is the refusals of `catalog` under `inventory` in a checkout whose crate `k`
/// holds `library` as its root: each one's code, its record and its reason, a reason outside
/// UTF-8 as its `repr`.
fn judged_under(inventory: &str, library: &str, catalog: &str) -> Vec<(String, String, String)> {
    let top = Scratch::new("catalog-refusals");
    let source = top.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("lib.rs"), library).unwrap();
    fs::write(
        top.0.join("crates/k/Cargo.toml"),
        "[package]\nname = \"k\"\n",
    )
    .unwrap();
    let inventory = json::parse(inventory).unwrap();
    let jobs = workflow_jobs(WORKFLOW).unwrap();
    let quint = listing(&top, "[]");
    let mut judge = Catalog::new(&top.0, &quint, &inventory, &[], &[]);
    let refusals = judge
        .refusals(&json::parse(catalog).unwrap(), &jobs)
        .unwrap();
    refusals
        .into_iter()
        .map(|refusal| {
            let record = match refusal.record {
                Value::String(text) => text.to_str().unwrap().to_owned(),
                other => json::line(&other),
            };
            let reason = match refusal.reason.to_str() {
                Some(reason) => reason.to_owned(),
                None => refusal.reason.repr(),
            };
            (refusal.code.to_owned(), record, reason)
        })
        .collect()
}

fn record(id: &str, job: &str, tests: &str, controls: &str, reference: &str) -> String {
    format!(
        r#"{{"id": "{id}", "property": "p", "transition": "t", "invariant": "i", "job": "{job}",
            "tests": {tests}, "controls": {controls}, "reference": "{reference}"}}"#
    )
}

#[test]
fn each_record_check_refuses_under_its_own_code_in_record_order() {
    let records = [
        record(
            "a",
            "workspace",
            r#"["m::t"]"#,
            r#"[{"test": "m::t", "violation": "assert!(true)"}]"#,
            "r",
        ),
        record("a", "workspace", r#"["m::t"]"#, "[]", "r"),
        record(
            "b",
            "nojob",
            r#"["m::u"]"#,
            r#"[{"test": "m::t", "violation": "never"}, {"test": "m::t", "violation": " "}]"#,
            " ",
        ),
        "5".to_owned(),
        record("c", "workspace", r#"["m::skip", "x::y"]"#, "[]", "r"),
    ];
    let catalog = format!(
        r#"{{"baseline": "b0", "records": [{}]}}"#,
        records.join(", ")
    );
    let refused = judged(&catalog);
    let rows: Vec<(&str, &str, &str)> = refused
        .iter()
        .map(|(code, record, reason)| (code.as_str(), record.as_str(), reason.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            (
                "baseline-mismatch",
                "null",
                "catalog baseline 'b0', inventory b1"
            ),
            ("duplicate-record", "a", "id repeats an earlier record"),
            ("missing-job", "b", "job 'nojob' is not a workflow job"),
            (
                "nonexistent-test",
                "b",
                "m::u is no #[test] fn under its module path in the k sources"
            ),
            (
                "missing-violation",
                "b",
                "'never' is absent from the attributes and body of m::t"
            ),
            (
                "missing-violation",
                "b",
                "control m::t names no violation text"
            ),
            (
                "missing-reference",
                "b",
                "the record names no independent reference"
            ),
            (
                "malformed-record",
                "3",
                "needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']"
            ),
            ("ignored-required-test", "c", "m::skip is a declared ignore"),
            (
                "nonexistent-test",
                "c",
                "x::y is not in the inventory for job workspace"
            ),
            (
                "gate-structure",
                "asan",
                "job asan needs timeout-minutes at least 20"
            ),
            (
                "gate-structure",
                "asan",
                "job asan lacks an evidence upload with if: always() and if-no-files-found: error"
            ),
            (
                "gate-structure",
                "asan",
                "job asan lacks a verify-receipts credit step under if: always()"
            ),
            (
                "missing-job",
                "qemu",
                "the enveloped domain qemu has no workflow job"
            ),
        ]
    );
}

#[test]
fn a_credited_job_that_no_record_names_is_an_uncovered_lane() {
    let catalog = format!(
        r#"{{"baseline": "b1", "records": [{}]}}"#,
        record(
            "a",
            "other",
            "[]",
            r#"[{"test": "m::t", "violation": "x"}]"#,
            "r"
        )
    );
    let refused = judged(&catalog);
    let uncovered: Vec<_> = refused
        .iter()
        .filter(|(code, ..)| code == "uncovered-lane")
        .collect();
    assert_eq!(
        uncovered,
        [&(
            "uncovered-lane".to_owned(),
            "workspace".to_owned(),
            "no record names the credited lane workspace; its credit step would credit nothing"
                .to_owned()
        )]
    );
}

#[test]
fn a_violation_that_holds_a_lone_surrogate_is_absent_from_every_control() {
    let control = r#"[{"test": "m::t", "violation": "\ud800x"}]"#;
    let catalog = format!(
        r#"{{"baseline": "b1", "records": [{}]}}"#,
        record("a", "workspace", r#"["m::t"]"#, control, "r")
    );
    let refused = judged(&catalog);
    let missing: Vec<_> = refused
        .iter()
        .filter(|(code, ..)| code == "missing-violation")
        .map(|(_, record, reason)| (record.as_str(), reason.as_str()))
        .collect();
    assert_eq!(
        missing,
        [(
            "a",
            "'\\ud800x' is absent from the attributes and body of m::t"
        )]
    );
}

/// A control's test id that holds a lone surrogate names no item, whatever its other parts name:
/// its violation is absent, where the text of the crate's one item `t` holds it, and it is no
/// `#[test]` function of the crate, where `t` is one. The control arm names `t` itself and is
/// refused under neither code.
#[test]
fn a_control_s_test_id_that_holds_a_lone_surrogate_names_no_item() {
    let inventory = INVENTORY.replace(r#""m::u"]"#, r#""m::u", "t", "\ud800", "m::\ud800"]"#);
    let refused = |wanted: &str, tests: &str| {
        let controls: Vec<String> = tests
            .split(' ')
            .map(|test| format!(r#"{{"test": "{test}", "violation": "assert"}}"#))
            .collect();
        let catalog = format!(
            r#"{{"baseline": "b1", "records": [{}]}}"#,
            record(
                "a",
                "workspace",
                r#"["t"]"#,
                &format!("[{}]", controls.join(", ")),
                "r"
            )
        );
        judged_under(
            &inventory,
            "#[test]\nfn t() {\n    assert!(true)\n}\n",
            &catalog,
        )
        .into_iter()
        .filter(|(code, ..)| code == wanted)
        .map(|(_, _, reason)| reason)
        .collect::<Vec<_>>()
    };
    for code in ["missing-violation", "nonexistent-test"] {
        assert_eq!(refused(code, "t"), Vec::<String>::new(), "{code}");
    }
    let ids = [r"\ud800", r"m::\ud800"];
    let missing = refused("missing-violation", &ids.join(" "));
    assert_eq!(missing.len(), 2, "{missing:?}");
    for (reason, test) in missing.iter().zip(ids) {
        let head = "'assert' is absent from the attributes and body of ";
        assert!(reason.contains(head) && reason.contains(test), "{reason}");
    }
    let undeclared = refused("nonexistent-test", &ids.join(" "));
    assert_eq!(undeclared.len(), 2, "{undeclared:?}");
    for (reason, test) in undeclared.iter().zip(ids) {
        let tail = " is no #[test] fn under its module path in the k sources";
        assert!(reason.contains(tail) && reason.contains(test), "{reason}");
    }
}

/// The listing holds a case named by the empty text. A Quint control's test id that holds a lone
/// surrogate names no case, so its text is empty, where the empty name reads that case's
/// outcome.
#[test]
fn a_quint_control_s_test_id_that_holds_a_lone_surrogate_names_no_listed_case() {
    let top = Scratch::new("catalog-quint-surrogate");
    let cases = format!("[{}]", case("", "suffix", r#""invariant": "Safety""#));
    let quint = listing(&top, &cases);
    let inventory = json::parse(INVENTORY).unwrap();
    let mut judge = Catalog::new(&top.0, &quint, &inventory, &[], &[]);
    let any = Text::from("*");
    let mut outcome = |test: Text| judge.control_text(&test, "quint", &any).unwrap();
    assert_eq!(outcome(Text::from("")), "ok Safety");
    let lone = Text::from_code_points([0xd800]).unwrap();
    assert_eq!(outcome(lone.clone()), "");
    // A crate's name is no part of a runner case's lookup.
    assert_eq!(
        judge.control_text(&Text::from(""), "quint", &lone).unwrap(),
        "ok Safety"
    );
}

/// A Quint record's control states the outcome of its case: the word the case expects and the
/// property it checks. A control that states another property, or the word alone, is refused as
/// `missing-violation`, and one that states the case's whole outcome is admitted.
#[test]
fn a_quint_control_that_states_another_outcome_than_its_case_s_is_refused() {
    let name = "suffix-mutant-skip-holes";
    let refused = |violation: &str| -> Vec<String> {
        let top = Scratch::new("catalog-quint-outcome");
        let declared = top.0.join("verification/quint");
        fs::create_dir_all(&declared).unwrap();
        let expected = format!(r#"{{"tests": ["{name}"], "blocked": {{}}}}"#);
        fs::write(declared.join("expected.json"), expected).unwrap();
        let outcome = r#""expected": "violation", "invariant": "NoConflict""#;
        let quint = listing(&top, &format!("[{}]", case(name, "suffix", outcome)));
        let inventory = json::parse(INVENTORY).unwrap();
        let jobs = workflow_jobs(WORKFLOW).unwrap();
        let control = format!(r#"[{{"test": "{name}", "violation": "{violation}"}}]"#);
        let tests = format!(r#"["{name}"]"#);
        let catalog = format!(
            r#"{{"baseline": "b1", "records": [{}]}}"#,
            record("q", "quint", &tests, &control, "r")
        );
        let mut judge = Catalog::new(&top.0, &quint, &inventory, &[], &[]);
        let refusals = judge.refusals(&json::parse(&catalog).unwrap(), &jobs);
        refusals
            .unwrap()
            .into_iter()
            .filter(|refusal| refusal.code == "missing-violation")
            .map(|refusal| refusal.reason.to_string())
            .collect()
    };
    for stated in ["violation Safety", "violation"] {
        assert_eq!(
            refused(stated),
            [format!("'{stated}' differs from the outcome of {name}")]
        );
    }
    assert_eq!(refused("violation NoConflict"), Vec::<String>::new());
}

/// A Quint control's test id that holds a lone surrogate is looked up behind the listing of the
/// runner's cases, so a listing that cannot be read is the listing's crash for such an id as it
/// is for any other.
#[test]
fn a_listing_that_fails_is_a_crash_for_a_test_id_that_holds_a_lone_surrogate() {
    let top = Scratch::new("catalog-quint-unlisted");
    let quint = listing(&top, "no listing");
    let inventory = json::parse(INVENTORY).unwrap();
    let mut judge = Catalog::new(&top.0, &quint, &inventory, &[], &[]);
    let any = Text::from("*");
    let lone = Text::from_code_points([0xd800]).unwrap();
    for test in [Text::from("suffix-safety"), lone] {
        let fault = judge.control_text(&test, "quint", &any).unwrap_err();
        assert_eq!(fault.class(), "Crash", "{fault}");
    }
}

#[test]
fn a_records_object_yields_a_malformed_record_for_each_key() {
    let refused = judged(r#"{"baseline": "b1", "records": {"x": 1, "y": 2}}"#);
    let malformed: Vec<_> = refused
        .iter()
        .filter(|(code, ..)| code == "malformed-record")
        .map(|(_, record, _)| record.as_str())
        .collect();
    assert_eq!(malformed, ["0", "1"]);
}

/// The crate `k` holds the workspace job in its library and lists tests for a second target.
/// The tools crate and the crate `aux` hold no workspace job: each requires tests of its library
/// and of an integration target, and the integration target of `aux` holds another job. Both
/// targets of the tools crate list `shared::holds`, and `unit` of `k` and `service` of `aux` both
/// list `twice::t`.
const PLACED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]},
                     "unit": {"tests": ["m::u", "twice::t"]}},
        "ignored": {}},
  "kestrike-tools": {"required": {
      "kestrike_tools": {"tests": ["tools::alpha::tests::holds", "tools::alpha::tests::helper", "shared::holds"]},
      "tools": {"tests": ["words::holds", "words::plain", "words::absent", "shared::holds"]}},
    "ignored": {"tools": ["words::skipped"]}},
  "aux": {"required": {"aux": {"tests": ["n::t", "lone"]},
                       "service": {"catalog": "other", "tests": ["runs", "idles", "twice::t"]}},
          "ignored": {}}}}"#;

/// The sources of [`PLACED`]. The holder's crate `k` holds a test at `n::t` and at
/// `words::holds`, the paths of a test of `aux` and of a case of the tools crate, each with
/// another body, so a lookup that searched the holder's crate or every crate would read another
/// function than the one the list places. `lone` is a test of the integration target of `aux`,
/// listed for its library, and `words::unlisted` a test no list holds.
const PLACED_SOURCES: [(&str, &str); 11] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n\n    fn u() {}\n}\nmod n {\n    #[test]\n    fn t() {\n        assert!(service())\n    }\n}\nmod words {\n    #[test]\n    fn holds() {\n        assert!(alpha())\n    }\n}\n",
    ),
    ("crates/kestrike-tools/Cargo.toml", "[package]\n"),
    ("crates/aux/Cargo.toml", "[package]\n"),
    ("crates/kestrike-tools/src/lib.rs", "pub mod tools;\n"),
    (
        "crates/kestrike-tools/src/tools/mod.rs",
        "include!(concat!(env!(\"OUT_DIR\"), \"/tools.rs\"));\n",
    ),
    (
        "crates/kestrike-tools/src/tools/alpha.rs",
        "#[cfg(test)]\nmod tests {\n    #[test]\n    fn holds() {\n        assert!(alpha())\n    }\n\n    fn helper() {}\n}\n",
    ),
    (
        "crates/kestrike-tools/tests/tools.rs",
        "include!(concat!(env!(\"OUT_DIR\"), \"/cases.rs\"));\n",
    ),
    (
        "crates/kestrike-tools/tests/words.rs",
        "#[test]\nfn holds() {\n    assert!(words())\n}\n\nfn plain() {}\n\n#[test]\nfn unlisted() {}\n",
    ),
    (
        "crates/aux/src/lib.rs",
        "mod n {\n    #[test]\n    fn t() {\n        assert!(aux())\n    }\n}\n",
    ),
    (
        "crates/aux/tests/service.rs",
        "#[test]\nfn runs() {\n    assert!(service())\n}\n\nfn idles() {}\n\n#[test]\nfn lone() {}\n",
    ),
];

/// The refusals of the workspace `records` under [`PLACED`] in a checkout of [`PLACED_SOURCES`],
/// without the ones every catalog of this file's workflow draws: each one's code and reason.
fn placed(records: &[String]) -> Vec<(String, String)> {
    let top = Scratch::new("catalog-placed");
    for (name, text) in PLACED_SOURCES {
        let path = top.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let catalog = format!(
        r#"{{"baseline": "b1", "records": [{}]}}"#,
        records.join(", ")
    );
    let (inventory, quint) = (json::parse(PLACED).unwrap(), listing(&top, "[]"));
    let mut judge = Catalog::new(&top.0, &quint, &inventory, &[], &[]);
    let jobs = workflow_jobs(WORKFLOW).unwrap();
    let refusals = judge.refusals(&json::parse(&catalog).unwrap(), &jobs);
    refusals
        .unwrap()
        .into_iter()
        .filter(|refusal| refusal.code != "gate-structure")
        .filter(|refusal| refusal.record != Value::String(Text::from("qemu")))
        .map(|refusal| (refusal.code.to_owned(), refusal.reason.to_string()))
        .collect()
}

fn control(test: &str, violation: &str) -> String {
    format!(r#"{{"test": "{test}", "violation": "{violation}"}}"#)
}

fn cites(id: &str, tests: &[&str], controls: &[String]) -> String {
    let tests: Vec<String> = tests.iter().map(|test| format!("\"{test}\"")).collect();
    let (tests, controls) = (tests.join(", "), controls.join(", "));
    record(
        id,
        "workspace",
        &format!("[{tests}]"),
        &format!("[{controls}]"),
        "r",
    )
}

/// A workspace record cites a test of each kind of target of another crate than the holder's: a
/// tool's test of the tools crate's library, a case of its test executable `tools`, a test of
/// another crate's library and one of its integration target, which holds another job. Each is
/// admitted with a control whose violation its own target's function holds and the holder's
/// function of the same path does not, beside the holder's own test and a test of the holder's
/// second target, which no rule places.
#[test]
fn a_cited_test_function_of_another_crate_s_required_target_is_admitted() {
    let tests = [
        "m::t",
        "m::u",
        "tools::alpha::tests::holds",
        "words::holds",
        "n::t",
        "runs",
    ];
    let controls = [
        control("m::t", "assert!(true)"),
        control("m::u", "fn u() {}"),
        control("tools::alpha::tests::holds", "assert!(alpha())"),
        control("words::holds", "assert!(words())"),
        control("n::t", "assert!(aux())"),
        control("runs", "assert!(service())"),
    ];
    let admitted = placed(&[cites("a", &tests, &controls)]);
    assert_eq!(admitted, Vec::<(String, String)>::new());
}

/// Each cited name stays refused. A name whose function in its own target is no `#[test]`
/// function or is absent is refused with the crate and target that list it, also where another
/// target of that crate holds a test of the name. A name no required list holds is refused though
/// a test function of it stands in a listed target's sources, and so is a name a registry row
/// ignores. A control is refused whose violation stands in another function than its own target's:
/// in another target's, or in the holder's function of the same path.
#[test]
fn a_cited_name_another_crate_lists_is_refused_as_a_holder_s_is() {
    let head = " is no #[test] fn under its module path in the target ";
    let untested = [
        ("words::plain", "tools of the kestrike-tools sources"),
        ("words::absent", "tools of the kestrike-tools sources"),
        (
            "tools::alpha::tests::helper",
            "kestrike_tools of the kestrike-tools sources",
        ),
        ("idles", "service of the aux sources"),
        ("lone", "aux of the aux sources"),
    ];
    let names: Vec<&str> = untested.iter().map(|(test, _)| *test).collect();
    let expected: Vec<(String, String)> = untested
        .iter()
        .map(|(test, place)| {
            let reason = format!("{test}{head}{place}");
            ("nonexistent-test".to_owned(), reason)
        })
        .collect();
    assert_eq!(placed(&[cites("a", &names, &[])]), expected);
    let found = placed(&[cites("a", &["words::unlisted", "words::skipped"], &[])]);
    let expected = [
        (
            "nonexistent-test",
            "words::unlisted is not in the inventory for job workspace",
        ),
        (
            "ignored-required-test",
            "words::skipped is a declared ignore",
        ),
    ];
    let expected = expected.map(|(code, reason)| (code.to_owned(), reason.to_owned()));
    assert_eq!(found, expected);
    let swapped = [
        ("words::holds", "assert!(alpha())"),
        ("tools::alpha::tests::holds", "assert!(words())"),
        ("runs", "assert!(aux())"),
        ("n::t", "assert!(service())"),
    ];
    let names: Vec<&str> = swapped.iter().map(|(test, _)| *test).collect();
    let controls: Vec<String> = swapped
        .iter()
        .map(|(test, violation)| control(test, violation))
        .collect();
    let expected: Vec<(String, String)> = swapped
        .iter()
        .map(|(test, violation)| {
            let reason = format!("'{violation}' is absent from the attributes and body of {test}");
            ("missing-violation".to_owned(), reason)
        })
        .collect();
    assert_eq!(placed(&[cites("a", &names, &controls)]), expected);
}

/// An id that two required targets list, one of them outside the holder's crate, belongs to no
/// one target, whether the second target stands in the same crate or in the holder's: each
/// citation is refused once, and its control's violation is judged against no text. A record of a
/// job that no target holds cites the same names with no test function asked of them.
#[test]
fn a_cited_id_that_two_required_targets_list_is_refused_and_another_job_s_is_unplaced() {
    let head = " is listed by the required targets ";
    let tail = ", and a cited test belongs to one target";
    let shared = [
        (
            "shared::holds",
            "kestrike_tools of crate kestrike-tools and tools of crate kestrike-tools",
        ),
        ("twice::t", "service of crate aux and unit of crate k"),
    ];
    let controls: Vec<String> = shared.iter().map(|(test, _)| control(test, "x")).collect();
    let expected: Vec<(String, String)> = shared
        .iter()
        .map(|(test, targets)| {
            let reason = format!("{test}{head}{targets}{tail}");
            ("nonexistent-test".to_owned(), reason)
        })
        .collect();
    assert_eq!(placed(&[cites("a", &[], &controls)]), expected);
    let other = record(
        "b",
        "nojob",
        r#"["words::plain", "shared::holds"]"#,
        "[]",
        "r",
    );
    let found = placed(&[cites("a", &["m::t"], &[]), other]);
    let expected = ("missing-job", "job 'nojob' is not a workflow job");
    assert_eq!(found, [(expected.0.to_owned(), expected.1.to_owned())]);
}
