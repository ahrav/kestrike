//! These tests exercise the catalog's record checks with small inventory, workflow, and crate
//! fixtures.

use std::fs;
use std::path::{Component, Path};

use super::catalog::{Catalog, checker_files, workflow_jobs};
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
    judged_with(inventory, library, None, catalog)
}

/// `judged_with` is [`judged_under`] in a checkout that also holds `declared`, a path of plain
/// names below its top and the text of the file there.
///
/// # Panics
///
/// `judged_with` panics ahead of its first write where that path holds a root, a prefix or a
/// `..`, so it writes no file outside the checkout.
fn judged_with(
    inventory: &str,
    library: &str,
    declared: Option<(&str, &str)>,
    catalog: &str,
) -> Vec<(String, String, String)> {
    if let Some((path, _)) = declared {
        let mut parts = Path::new(path).components();
        let plain = parts.all(|part| matches!(part, Component::Normal(_)));
        assert!(plain, "{path} is no path of plain names below the top");
    }
    let top = Scratch::new("catalog-refusals");
    let source = top.0.join("crates/k/src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("lib.rs"), library).unwrap();
    fs::write(
        top.0.join("crates/k/Cargo.toml"),
        "[package]\nname = \"k\"\n",
    )
    .unwrap();
    if let Some((path, text)) = declared {
        let path = top.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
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

/// The inventory of the cases on a test's expected panic text: the catalog derives each test of
/// `lib`, and `m::several` is a test of a target it does not derive.
const PANICS_INVENTORY: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {},
  "ordinary": {"k": {"ignored": {}, "required": {
    "lib": {"catalog": true, "tests": ["m::expects", "m::plain", "m::bare", "m::escaped",
                                       "m::continued", "m::conditional", "m::empty"]},
    "other": {"tests": ["m::several"]}}}}}"#;

const PANICS: &str = r#"mod m {
    #[test]
    #[should_panic(expected = "slot 7 is reused ahead of its barrier")]
    fn expects() {
        assert!(armed(), "the fixture is armed");
        release(7);
    }

    #[test]
    fn plain() {
        panic!("a plain panic");
    }

    #[test]
    #[should_panic]
    fn bare() {
        panic!("a bare panic");
    }

    #[test]
    #[should_panic(expected = "the owner \"a\" and\tits slot")]
    fn escaped() {}

    #[should_panic(expected = "a first line \
                               and a second")]
    #[test]
    fn continued() {}

    #[test]
    #[should_panic(
        expected = "a text over several lines"
    )]
    fn several() {
        assert!(armed(), "the fixture is armed");
    }

    #[test]
    #[cfg_attr(not(miri), should_panic(expected = "a text under a condition"))]
    fn conditional() {}

    #[test]
    #[should_panic(expected = "")]
    fn empty() {
        panic!("a panic under the empty text");
    }
}
"#;

/// A second crate, which the inventory does not name. It defines `m::expects` under another
/// expected text, the message of the guard in [`PANICS`]. A read of the expected text under `*`
/// would find no one definition of `m::expects`, and a read in this crate would find this text;
/// either would admit the guard's message, which the read in the control's crate refuses.
const DECOY: (&str, &str) = (
    "crates/j/src/lib.rs",
    "mod m {\n    #[test]\n    #[should_panic(expected = \"the fixture is armed\")]\n    fn expects() {}\n}\n",
);

/// `violations` is each refusal that the record `a`, of the job `workspace`, draws under
/// [`PANICS_INVENTORY`] in a checkout whose crate `k` holds [`PANICS`] beside the crate of
/// [`DECOY`]: its code and its reason. Each of `controls` is a test and its violation as the
/// catalog's JSON spells it.
fn violations(controls: &[(&str, &str)]) -> Vec<String> {
    let controls: Vec<String> = controls
        .iter()
        .map(|(test, violation)| format!(r#"{{"test": "{test}", "violation": "{violation}"}}"#))
        .collect();
    let catalog = format!(
        r#"{{"baseline": "b1", "records": [{}]}}"#,
        record(
            "a",
            "workspace",
            r#"["m::expects"]"#,
            &format!("[{}]", controls.join(", ")),
            "r"
        )
    );
    of_record_a(judged_with(PANICS_INVENTORY, PANICS, Some(DECOY), &catalog))
}

/// Each of `refusals` that names the record `a`, as its code and its reason.
fn of_record_a(refusals: Vec<(String, String, String)>) -> Vec<String> {
    let of_a = refusals.into_iter().filter(|(_, record, _)| record == "a");
    of_a.map(|(code, _, reason)| format!("{code}: {reason}"))
        .collect()
}

/// The record `a` draws no refusal, under any code.
const ADMITTED: [&str; 0] = [];

/// The test `m::expects` passes on a panic whose message holds its expected text. A control is
/// admitted where its violation is that text or a part of it. The message of a guard in the
/// body stands in the function's text and outside the expected text, and is refused with the
/// expected text in its reason. A text in neither keeps the reason of a text the function lacks:
/// here one that holds the expected text and more, so the expected text is held to hold the
/// violation and not the reverse. Both are refused behind an admitted control of their record.
/// The empty expected text of `m::empty` is a text as well, and it holds no violation: a message
/// of that function's body is refused with the empty text in its reason.
#[test]
fn a_violation_is_held_to_the_expected_panic_text_of_its_test() {
    let whole = ("m::expects", "slot 7 is reused ahead of its barrier");
    let part = ("m::expects", "reused ahead");
    assert_eq!(violations(&[whole, part]), ADMITTED);
    let guard = ("m::expects", "the fixture is armed");
    let neither = ("m::expects", "slot 7 is reused ahead of its barrier again");
    assert_eq!(
        violations(&[part, guard, neither]),
        [
            "missing-violation: 'the fixture is armed' is absent from the expected panic text \
             'slot 7 is reused ahead of its barrier' of m::expects",
            "missing-violation: 'slot 7 is reused ahead of its barrier again' is absent from the \
             attributes and body of m::expects",
        ]
    );
    let under_empty = ("m::empty", "a panic under the empty text");
    assert_eq!(
        violations(&[part, under_empty]),
        [
            "missing-violation: 'a panic under the empty text' is absent from the expected panic \
             text '' of m::empty"
        ]
    );
}

/// A test with no `should_panic`, and one with the bare attribute, names no expected text. A
/// control of either is admitted on a text of its function and refused on a text the function
/// lacks.
#[test]
fn a_test_that_names_no_expected_panic_text_is_judged_by_its_function_s_text() {
    for (test, said) in [("m::plain", "a plain panic"), ("m::bare", "a bare panic")] {
        assert_eq!(violations(&[(test, said)]), ADMITTED, "{test}");
        assert_eq!(
            violations(&[(test, said), (test, "never")]),
            [format!(
                "missing-violation: 'never' is absent from the attributes and body of {test}"
            )]
        );
    }
}

/// The expected text is the literal as the compiler decodes it, and the violation is the text
/// the catalog's JSON gives. The literal of `m::escaped` holds two escaped quotes and a tab: the
/// decoded text is admitted, where the function's text as written lacks it, and the literal's
/// own spelling with its backslashes, which the function's text holds, is refused. The literal
/// of `m::continued` runs over two lines, and its text behind the line continuation is admitted.
#[test]
fn the_expected_panic_text_is_the_literal_as_the_compiler_decodes_it() {
    let decoded = ("m::escaped", r#"the owner \"a\" and\tits slot"#);
    let joined = ("m::continued", "a first line and a second");
    assert_eq!(violations(&[decoded, joined]), ADMITTED);
    let spelled = ("m::escaped", r#"the owner \\\"a\\\" and\\tits slot"#);
    let broken = ("m::continued", r"a first line \\");
    assert_eq!(
        violations(&[decoded, spelled, joined, broken]),
        [
            r#"missing-violation: 'the owner \\"a\\" and\\tits slot' is absent from the expected panic text 'the owner "a" and\tits slot' of m::escaped"#,
            r"missing-violation: 'a first line \\' is absent from the attributes and body of m::continued",
        ]
    );
}

/// A declaration with no body names no expected text under the bare attribute, and the reader's
/// item of it runs on through the body of the next function of the macro's input. A control of
/// the declaration is judged by the declaration's own text: it is admitted on a text of its
/// header and refused on a text that stands in the next function's body alone.
#[test]
fn a_violation_in_the_item_behind_a_declaration_with_no_body_is_refused() {
    let library = r#"mod m {
    cases! {
        #[test]
        #[should_panic]
        fn t(),
        #[test]
        fn u() {
            panic!("neighbor")
        }
    }
}
"#;
    let judged = |violation: &str| {
        let control = format!(r#"[{{"test": "m::t", "violation": "{violation}"}}]"#);
        let record = record("a", "workspace", r#"["m::t"]"#, &control, "r");
        let catalog = format!(r#"{{"baseline": "b1", "records": [{record}]}}"#);
        of_record_a(judged_under(INVENTORY, library, &catalog))
    };
    assert_eq!(judged("fn t()"), ADMITTED);
    assert_eq!(
        judged("neighbor"),
        ["missing-violation: 'neighbor' is absent from the attributes and body of m::t"]
    );
}

/// The attribute of `m::several` runs over several lines below `#[test]`, so it stands above the
/// function's item, and the catalog does not derive the test. Its expected text is read there:
/// the text and a part of it are admitted, where the item's text lacks both, and the message of
/// the guard in the body is refused.
#[test]
fn an_expected_panic_text_over_several_lines_is_read_above_the_function_s_item() {
    let whole = ("m::several", "a text over several lines");
    let part = ("m::several", "over several");
    assert_eq!(violations(&[whole, part]), ADMITTED);
    assert_eq!(
        violations(&[part, ("m::several", "the fixture is armed")]),
        [
            "missing-violation: 'the fixture is armed' is absent from the expected panic text \
             'a text over several lines' of m::several"
        ]
    );
}

/// `m::conditional` states its `should_panic` inside a `cfg_attr`, a form whose expected text is
/// not read. Its control is refused under one reason for a violation that the function's text
/// holds and for one it lacks, so neither falls to the rule of a test with no expected text.
#[test]
fn a_should_panic_of_an_unread_form_refuses_its_control_whatever_the_violation() {
    let reason = "missing-violation: the expected panic text of m::conditional is unreadable: \
                  should_panic stands in another form than one #[should_panic] or one \
                  #[should_panic(expected = \"<text>\")], or differs between the places of the \
                  function";
    for violation in ["a text under a condition", "never"] {
        assert_eq!(
            violations(&[("m::conditional", violation)]),
            [reason],
            "{violation}"
        );
    }
}

/// A `tlc` control states the outcome of its runner case, and the rule of an expected panic text
/// reads no function for it. The crate holds a function of the case's name whose expected text
/// is another text: the control draws no refusal on a part of the case's outcome, and is refused
/// on the function's expected text, which the outcome lacks. The fixture's workflow holds no job
/// `tlc`, so the record draws that one refusal in both runs, and each list names it.
#[test]
fn a_tlc_control_is_judged_by_its_case_s_outcome_beside_a_function_of_its_name() {
    let library = "#[test]\n#[should_panic(expected = \"another text\")]\nfn NoConflict() {}\n";
    let declared = (
        "verification/tlc/expected.json",
        r#"{"profiles": {"pr": ["NoConflict"]}}"#,
    );
    let refused = |violation: &str| {
        let control = format!(r#"[{{"test": "NoConflict", "violation": "{violation}"}}]"#);
        let record = record("a", "tlc", r#"["NoConflict"]"#, &control, "r")
            .replace(r#""job": "tlc""#, r#""job": "tlc", "module": "pr""#);
        let catalog = format!(r#"{{"baseline": "b1", "records": [{record}]}}"#);
        of_record_a(judged_with(INVENTORY, library, Some(declared), &catalog))
    };
    let no_job = "missing-job: job 'tlc' is not a workflow job";
    assert_eq!(refused("Invariant NoConflict is violated"), [no_job]);
    assert_eq!(
        refused("another text"),
        [
            no_job,
            "missing-violation: 'another text' is absent from the attributes and body of \
             NoConflict"
        ]
    );
}

/// A tag comparison control states a flag of its site, and the rule of an expected panic text
/// reads no function for it. The crate holds a function of the site's name whose expected text
/// is another text: the control draws no refusal on a flag of the site, and is refused on the
/// function's expected text, which no flag of the site equals. The fixture's workflow holds no
/// tag comparison job, so the record draws that one refusal in both runs, and each list names
/// it.
#[test]
fn a_tag_comparison_control_is_judged_by_its_site_s_flags_beside_a_function_of_its_name() {
    let library = "#[test]\n#[should_panic(expected = \"another text\")]\nfn early_return() {}\n";
    let declared = (
        "verification/tag-compare/expected.json",
        r#"{"tests": ["early_return"], "sites": [{"site": "early_return",
            "flags": ["a branch on a partial comparison"]}]}"#,
    );
    let refused = |violation: &str| {
        let control = format!(r#"[{{"test": "early_return", "violation": "{violation}"}}]"#);
        let record = record(
            "a",
            "tag-compare-aarch64",
            r#"["early_return"]"#,
            &control,
            "r",
        );
        let catalog = format!(r#"{{"baseline": "b1", "records": [{record}]}}"#);
        of_record_a(judged_with(INVENTORY, library, Some(declared), &catalog))
    };
    let no_job = "missing-job: job 'tag-compare-aarch64' is not a workflow job";
    assert_eq!(refused("a branch on a partial comparison"), [no_job]);
    assert_eq!(
        refused("another text"),
        [
            no_job,
            "missing-violation: 'another text' is absent from the attributes and body of \
             early_return"
        ]
    );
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

/// The files that the judgment opens by their paths in the checkout for a checker job, worked
/// by hand from the readers: a record's job is held to its checker's declaration, the Kani
/// judge expands its declaration against the Verus lane's declaration and trust inventory, and
/// a credited job is asked for its profiles where it is one of the three profiled jobs. So a
/// catalog with a record of the Quint lane and one of the Kani lane, under a workflow that
/// credits the jobs `tlc`, `rc11` and `workspace`, names five files in the checkers' order: no
/// file for `rc11`, which has no profiles and no record, and none for a lane with no checker.
/// A list of the Quint declaration alone, one without the Kani judge's two further files and
/// one with a declaration for every credited job each differ from it.
#[test]
fn the_judgment_s_checker_files_are_those_of_the_recorded_jobs_and_of_the_credited_profiled_jobs() {
    let catalog = r#"{"records": [{"id": "a", "job": "quint"}, {"id": "b", "job": "workspace"},
        {"id": "c", "job": "kani"}, {"id": "d", "job": "quint"}, "no record", {"job": 7}]}"#;
    let credited = |job: &str| {
        format!(
            "  {job}:\n    steps:\n      - if: always()\n        run: bash scripts/tool.sh verify-receipts credit --job {job}\n"
        )
    };
    let workflow = format!(
        "jobs:\n{}{}{}  genmc:\n    steps:\n      - run: true\n",
        credited("tlc"),
        credited("rc11"),
        credited("workspace")
    );
    let jobs = workflow_jobs(&workflow).unwrap();
    let files = checker_files(&json::parse(catalog).unwrap(), &jobs).unwrap();
    assert_eq!(
        files,
        [
            "verification/kani/expected.json",
            "verification/verus/expected.json",
            "verification/verus/inventory.json",
            "verification/tlc/expected.json",
            "verification/quint/expected.json",
        ]
    );
    let none = checker_files(&json::parse(r#"{"records": []}"#).unwrap(), &[]).unwrap();
    assert!(none.is_empty(), "{none:?}");
}
