//! These tests exercise the catalog's record checks with small inventory, workflow, and crate
//! fixtures.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path};

use super::catalog::{Builds, Catalog, checker_files, workflow_jobs};
use super::checker::QUINT_DECLARATION;
use super::fault::Fault;
use super::lane::Mode;
use super::placement::{Place, Resolved};
use super::quint_cases_tests::{case, listing};
use super::quint_declaration::QuintDeclaration;
use crate::control_text::Start;
use crate::control_text::built_tests::{Strict, rows};
use crate::json::{self, Integer, Text, Value};
use crate::paths::tests::Scratch;

/// The workspace lane's test build on each architecture, which a record of a job that names
/// no build of its own is read for.
const PLAIN: Builds = Builds::Each(Mode::Plain);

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

/// The jobs of the lanes whose command compiles one build, each on a runner of one
/// architecture, behind [`WORKFLOW`]: a record of such a lane is read for the build on its
/// job's runner. The `asan` job of [`WORKFLOW`] takes its runner here.
const RUNNERS: &str = concat!(
    "  asan:\n    runs-on: [self-hosted, linux, x64, heavy]\n",
    "  miri:\n    runs-on: [self-hosted, linux, x64, heavy]\n",
    "  sweep:\n    runs-on: [self-hosted, linux, x64, heavy]\n",
    "  loom:\n    runs-on: [self-hosted, linux, x64, heavy]\n",
    "  kani:\n    runs-on: [self-hosted, linux, x64, heavy]\n",
    "  qemu:\n    runs-on: [self-hosted, linux, x64, heavy]\n",
    "  nightly:\n    runs-on: [self-hosted, linux, x64, ",
    "\"${{ github.event_name == 'push' && 'build' || 'heavy' }}\"]\n",
);

/// A job's architecture is that of its runner's labels. A comment behind them on the line is no
/// label, and a line whose labels name no architecture establishes none.
#[test]
fn a_comment_behind_a_job_s_runner_names_no_architecture() {
    use super::lane::Arch;

    let arch = |runner: &str| {
        let script = format!("name: checks\njobs:\n  one:\n    runs-on: {runner}\n");
        workflow_jobs(&script).unwrap()[0].1.arch
    };
    assert_eq!(arch("[self-hosted, arm64] # was x64"), Some(Arch::Aarch64));
    assert_eq!(arch("ubuntu-24.04\t# was arm64"), None);
    assert_eq!(arch("[x64#2, \"a # b\", arm64]"), Some(Arch::Aarch64));
    assert_eq!(arch("[x64, \"a # b\", arm64]"), None);
}

/// The jobs of [`WORKFLOW`] with the lanes' jobs of [`RUNNERS`].
fn lane_jobs() -> Vec<(Text, super::catalog::WorkflowJob)> {
    workflow_jobs(&format!("{WORKFLOW}{RUNNERS}")).unwrap()
}

/// The crate whose library the lane script of a fixture's checkout runs for the lanes `miri`,
/// `sweep` and `qemu`: the one that the fixture's `miri` entry names, else its `qemu` entry,
/// else `k`. A fixture states its kernel by those entries, and a case that plants an entry
/// of another crate than the command's names the command's crate itself.
fn lane_library(inventory: &Value) -> String {
    let named = |lane: &str| {
        let Value::Object(members) = inventory else {
            return None;
        };
        match members.get(lane) {
            Some(Value::Object(entry)) => match entry.get("crate") {
                Some(Value::String(krate)) => krate.to_str().map(str::to_owned),
                _ => None,
            },
            _ => None,
        }
    };
    named("miri")
        .or_else(|| named("qemu"))
        .unwrap_or_else(|| "k".to_owned())
}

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

/// A job starts the credit command where one of its steps holds the tool's credit words,
/// under the exact condition, under another spelling of it and under none, and does not
/// where no step holds them. `credit` stays the narrower reading, of the exact condition
/// alone. A reader that took the two members for one would call the job of a step under
/// another spelling, or under no condition, one that starts no credit command.
#[test]
fn a_job_starts_the_credit_command_under_any_condition_of_the_step_that_holds_it() {
    let exact = "        if: always()\n        run: bash";
    assert_eq!(WORKFLOW.matches(exact).count(), 1);
    for (condition, credit) in [
        ("        if: always()\n", true),
        ("        if:  always()\n", false),
        ("        if: ${{ always() }}\n", false),
        ("", false),
    ] {
        let spelled = WORKFLOW.replace(exact, &format!("{condition}        run: bash"));
        let (_, workspace) = &workflow_jobs(&spelled).unwrap()[1];
        assert_eq!(
            (workspace.credit, workspace.starts_credit),
            (credit, true),
            "{condition:?}"
        );
    }
    let script = WORKFLOW.replace(
        "tool.sh verify-receipts credit",
        "verify-receipts.py credit",
    );
    let jobs = workflow_jobs(&script).unwrap();
    assert!(!jobs[1].1.starts_credit && !jobs[2].1.starts_credit);
}

#[test]
fn a_workflow_without_its_jobs_line_is_a_value_error() {
    let fault = workflow_jobs("name: checks\n  workspace:\n").unwrap_err();
    assert_eq!(fault.to_string(), "ValueError: 'jobs:' is not in list");
}

const INVENTORY: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {},
  "ordinary": {"k": {"required": {"k": {"catalog": true, "tests": ["m::t", "m::u"]}},
                      "ignored": {"k": ["m::skip"]}}}}"#;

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
    let declaration = QuintDeclaration::new(&top.0);
    let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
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
                "m::u is no #[test] fn under its module path in the target k of the k sources"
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
        let tail = " is no #[test] fn under its module path in the target k of the k sources";
        assert!(reason.contains(tail) && reason.contains(test), "{reason}");
    }
}

/// The inventory of the cases on a test's expected panic text: the catalog derives each test of
/// the library's list `k`, `m::several` among them, which the reader from one root reads as a
/// test behind its several-line attribute.
const PANICS_INVENTORY: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {},
  "ordinary": {"k": {"ignored": {}, "required": {
    "k": {"catalog": true, "tests": ["m::expects", "m::plain", "m::bare", "m::escaped",
                                     "m::continued", "m::conditional", "m::empty",
                                     "m::several"]}}}}}"#;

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

/// The catalog's lookup from one root reads no function inside a macro call's input, and no
/// declaration with no body, as a test of its target. A record that cites one is refused for
/// its test, and for its control's test, before the control is credited: on a text of the
/// declaration's header as on a text that stands in the next function's body alone. So this
/// case no longer shows where the declaration's text ends, which
/// `control_text::expected_tests::the_own_text_of_a_declaration_with_no_body_ends_ahead_of_the_next_item`
/// still judges.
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
    let unplaced = "nonexistent-test: m::t is no #[test] fn under its module path in the target k \
                    of the k sources";
    assert_eq!(
        judged("fn t()"),
        [
            unplaced,
            unplaced,
            "missing-violation: 'fn t()' is absent from the attributes and body of m::t",
        ]
    );
    assert_eq!(
        judged("neighbor"),
        [
            unplaced,
            unplaced,
            "missing-violation: 'neighbor' is absent from the attributes and body of m::t",
        ]
    );
}

/// The attribute of `m::several` runs over several lines below `#[test]`, so it stands above the
/// item that the read of the expected text takes. The catalog's lookup reads the
/// whole run, so the test is one of its target `k`. Its expected text is read there:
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
                  function, or macro syntax hides where the function's body opens";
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
/// outcome. A job that reads Rust source has no runner case: the same name gives it no text, so
/// no lookup among the crates' sources stands behind a runner's.
#[test]
fn a_quint_control_s_test_id_that_holds_a_lone_surrogate_names_no_listed_case() {
    let top = Scratch::new("catalog-quint-surrogate");
    let cases = format!("[{}]", case("", "suffix", r#""invariant": "Safety""#));
    let quint = listing(&top, &cases);
    let inventory = json::parse(INVENTORY).unwrap();
    let declaration = QuintDeclaration::new(&top.0);
    let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
    let mut outcome = |test: Text| judge.runner_text(&test, "quint").unwrap().unwrap();
    assert_eq!(outcome(Text::from("")), "ok Safety");
    let lone = Text::from_code_points([0xd800]).unwrap();
    assert_eq!(outcome(lone), "");
    for job in ["workspace", "miri"] {
        let text = judge.runner_text(&Text::from(""), job).unwrap();
        assert!(text.is_none(), "{job}");
    }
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
        let declaration = QuintDeclaration::new(&top.0);
        let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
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
    let declaration = QuintDeclaration::new(&top.0);
    let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
    let lone = Text::from_code_points([0xd800]).unwrap();
    for test in [Text::from("suffix-safety"), lone] {
        let fault = judge.runner_text(&test, "quint").unwrap_err();
        assert_eq!(fault.class(), "Crash", "{fault}");
    }
}

/// The catalog's lookup of the Quint declaration returns the parse its command lends. The lent
/// parse is taken first here and the file then replaced by another valid text: a lookup that
/// returned a read of its own would return the second text. The file is then removed, and a
/// new catalog over the same lent parse still returns it: a lookup that read the path ahead of
/// the lent parse and handed that read's fault on would end in the crash of an absent file.
/// A declaration that repeats a member inside `blocked`, which the lookup of the names does not
/// read, is the lent parse's crash at the lookup itself and in the catalog's judgment of a
/// Quint record that cites a declared test, with no check of the mapping behind either. `credit`
/// and `row` judge the catalog through that lookup and run no check of the mapping, so a
/// lookup that fell back to a read that keeps the last value would pass the file for them. The
/// refusal is kept as a parse is: once a valid text stands at the path, both calls of the same
/// lent declaration still give the crash, where a reader that kept a parse and an absent open
/// but read a refused file again would take the repaired text.
#[test]
fn the_quint_lookup_takes_the_parse_its_command_lends_and_its_refusal_of_a_repeated_member() {
    let top = Scratch::new("catalog-quint-lent");
    let file = top.0.join(QUINT_DECLARATION);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let quint = listing(&top, "[]");
    let inventory = json::parse(INVENTORY).unwrap();
    let first = json::parse(r#"{"tests": ["first"], "blocked": {}}"#).unwrap();
    fs::write(&file, json::line(&first)).unwrap();
    let lent = QuintDeclaration::new(&top.0);
    assert_eq!(lent.value(), Ok(&first));
    fs::write(&file, r#"{"tests": ["second"], "blocked": {}}"#).unwrap();
    let mut judge = Catalog::new(&top.0, &quint, &lent, &inventory, &[], &[]);
    assert_eq!(judge.checker_declaration("quint"), Ok(&first));
    fs::remove_file(&file).unwrap();
    let mut judge = Catalog::new(&top.0, &quint, &lent, &inventory, &[], &[]);
    assert_eq!(judge.checker_declaration("quint"), Ok(&first));
    let repeating = r#"{"tests": ["t"], "blocked": {"t": "one", "t": "two"}}"#;
    fs::write(&file, repeating).unwrap();
    let lent = QuintDeclaration::new(&top.0);
    let crash = format!("Crash: unreadable {}: repeated member t", file.display());
    let mut judge = Catalog::new(&top.0, &quint, &lent, &inventory, &[], &[]);
    let fault = judge.checker_declaration("quint").unwrap_err();
    assert_eq!(fault.to_string(), crash);
    let control = r#"[{"test": "t", "violation": "v"}]"#;
    let cited = format!(
        r#"{{"baseline": "b1", "records": [{}]}}"#,
        record("q", "quint", r#"["t"]"#, control, "r")
    );
    let jobs = workflow_jobs(WORKFLOW).unwrap();
    let mut judge = Catalog::new(&top.0, &quint, &lent, &inventory, &[], &[]);
    let judged = judge.refusals(&json::parse(&cited).unwrap(), &jobs);
    let fault = judged.err().expect("the record's judgment asks the lookup");
    assert_eq!(fault.to_string(), crash);
    fs::write(&file, r#"{"tests": ["t"], "blocked": {}}"#).unwrap();
    assert_eq!(lent.standing().unwrap_err().to_string(), crash);
    assert_eq!(lent.value().unwrap_err().to_string(), crash);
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
/// catalog with a record of the Quint lane and one of the Kani lane, under a workflow whose
/// jobs `tlc`, `rc11` and `workspace` start the credit command, names five files in the
/// checkers' order: no file for `rc11`, which has no profiles and no record, and none for a
/// lane with no checker. The job `tlc` starts the command under another condition than
/// `always()`, as the admission asks a profiled job's profiles under any condition of that
/// step: a list for the profiled jobs whose step holds `if: always()` alone leaves the TLC
/// lane's declaration out.
/// A list of the Quint declaration alone, one without the Kani judge's two further files and
/// one with a declaration for every credited job each differ from it.
#[test]
fn the_judgment_s_checker_files_are_those_of_the_recorded_jobs_and_of_the_credited_profiled_jobs() {
    let catalog = r#"{"records": [{"id": "a", "job": "quint"}, {"id": "b", "job": "workspace"},
        {"id": "c", "job": "kani"}, {"id": "d", "job": "quint"}, "no record", {"job": 7}]}"#;
    let credited = |job: &str, condition: &str| {
        format!(
            "  {job}:\n    steps:\n      - if: {condition}\n        run: bash scripts/tool.sh verify-receipts credit --job {job}\n"
        )
    };
    let workflow = format!(
        "jobs:\n{}{}{}  genmc:\n    steps:\n      - run: true\n",
        credited("tlc", "success()"),
        credited("rc11", "always()"),
        credited("workspace", "always()")
    );
    let jobs = workflow_jobs(&workflow).unwrap();
    let started: Vec<(&str, bool, bool)> = ["tlc", "rc11", "workspace"]
        .into_iter()
        .map(|name| {
            let job = &jobs
                .iter()
                .find(|(job, _)| job.to_str() == Some(name))
                .unwrap()
                .1;
            (name, job.credit, job.starts_credit)
        })
        .collect();
    assert_eq!(
        started,
        [
            ("tlc", false, true),
            ("rc11", true, true),
            ("workspace", true, true)
        ]
    );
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

/// The crate `k` holds the workspace job in its library and lists tests for a second target.
/// The tools crate and the crate `aux` hold no workspace job: each requires tests of its library
/// and of an integration target, and the integration target of `aux` holds another job. Both
/// targets of the tools crate list `shared::holds`, and `unit` of `k` and `service` of `aux` both
/// list `twice::t`. Both holders list `each::t`, as the declaration lists a test that a record of
/// each one's job cites. The holder's target ignores `words::kept`, which the tools crate lists,
/// and a target of `aux` whose name holds a lone surrogate lists `surrogate::t`.
const PLACED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t", "each::t"]},
                     "unit": {"tests": ["m::u", "twice::t"]}},
        "ignored": {"k": ["words::kept"]}},
  "kestrike-tools": {"required": {
      "kestrike_tools": {"tests": ["tools::alpha::tests::holds", "tools::alpha::tests::helper", "shared::holds"]},
      "tools": {"tests": ["words::holds", "words::plain", "words::absent", "words::kept", "shared::holds"]}},
    "ignored": {"tools": ["words::skipped"]}},
  "aux": {"required": {"aux": {"tests": ["n::t", "lone"]},
                       "service": {"catalog": "other",
                                   "tests": ["runs", "idles", "both", "twice::t", "each::t"]},
                       "\ud800": {"tests": ["surrogate::t"]}},
          "ignored": {}}}}"#;

/// The sources of [`PLACED`]. The holder's crate `k` holds a test at `n::t`, at `words::holds`
/// and at `words::plain`, the paths of a test of `aux` and of two names of the tools crate's
/// cases, each with another body, so a lookup that searched the holder's crate or every crate
/// would read another function than the one the list places. The library of `aux` holds a test
/// at `both` and at `idles`, the paths of a test and of a plain function of its integration
/// target, so a lookup that fell back to the crate's roots would too. `lone` is a test of the
/// integration target of `aux`, listed for its library, and `words::unlisted` and `m::spare` are
/// tests no list holds. Each holder's target holds `each::t` with a body of its own: the library
/// of `k`, and the integration target `service` of `aux`, whose library holds a decoy of that
/// path with a third body. The library of `aux` holds `surrogate::t`. The second target `unit`
/// of `k` holds `m::u` as a test in its own file, where the library holds a plain function of
/// that path.
const PLACED_SOURCES: [(&str, &str); 13] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/tests/unit.rs",
        "mod m {\n    #[test]\n    fn u() {\n        assert!(unit())\n    }\n}\n",
    ),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n\n    fn u() {}\n\n    #[test]\n    fn spare() {}\n}\nmod n {\n    #[test]\n    fn t() {\n        assert!(service())\n    }\n}\nmod words {\n    #[test]\n    fn holds() {\n        assert!(alpha())\n    }\n\n    #[test]\n    fn plain() {}\n}\nmod each {\n    #[test]\n    fn t() {\n        assert!(holder())\n    }\n}\n",
    ),
    (
        "crates/kestrike-tools/Cargo.toml",
        "[package]\nname = \"kestrike-tools\"\nedition = \"2024\"\n",
    ),
    ("crates/kestrike-tools/build.rs", "fn main() {}\n"),
    ("crates/aux/Cargo.toml", "[package]\nname = \"aux\"\n"),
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
        "::core::include!(::core::concat!(::core::env!(\"OUT_DIR\"), \"/cases.rs\"));\n",
    ),
    (
        "crates/kestrike-tools/tests/words.rs",
        "#[test]\nfn holds() {\n    assert!(words())\n}\n\nfn plain() {}\n\n#[test]\nfn unlisted() {}\n\n#[test]\nfn kept() {}\n",
    ),
    (
        "crates/aux/src/lib.rs",
        "mod n {\n    #[test]\n    fn t() {\n        assert!(aux())\n    }\n}\nmod each {\n    #[test]\n    fn t() {\n        assert!(decoy())\n    }\n}\nmod surrogate {\n    #[test]\n    fn t() {}\n}\n\n#[test]\nfn both() {\n    assert!(library())\n}\n\n#[test]\nfn idles() {}\n",
    ),
    (
        "crates/aux/tests/service.rs",
        "#[test]\nfn runs() {\n    assert!(service())\n}\n\nfn idles() {}\n\n#[test]\nfn lone() {}\n\n#[test]\nfn both() {\n    assert!(integration())\n}\n\nmod each {\n    #[test]\n    fn t() {\n        assert!(other())\n    }\n}\n",
    ),
];

/// The refusals of `records` under `inventory` in a checkout of `sources`, without the ones of
/// the gate's structure: each one's record, code and reason.
fn judged_in(
    sources: &[(&str, &str)],
    inventory: &Value,
    records: &[String],
) -> Vec<(Value, String, String)> {
    judging(sources, inventory, records).unwrap()
}

/// What [`judged_in`] unwraps: the judgment's refusals, or the fault that ends it.
fn judging(
    sources: &[(&str, &str)],
    inventory: &Value,
    records: &[String],
) -> Result<Vec<(Value, String, String)>, Fault> {
    let top = Scratch::new("catalog-placed");
    for (name, text) in sources {
        let path = top.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    judging_at(&top, inventory, records)
}

/// What [`judging`] answers in the checkout at `top`, whose sources stand.
fn judging_at(
    top: &Scratch,
    inventory: &Value,
    records: &[String],
) -> Result<Vec<(Value, String, String)>, Fault> {
    let Value::Object(members) = inventory else {
        panic!("the inventory is a map");
    };
    let catalog = format!(
        r#"{{"baseline": {}, "records": [{}]}}"#,
        json::line(members.get("baseline").expect("a baseline")),
        records.join(", ")
    );
    let quint = listing(top, "[]");
    let library = lane_library(inventory);
    let declaration = QuintDeclaration::new(&top.0);
    let mut judge =
        Catalog::new(&top.0, &quint, &declaration, inventory, &[], &[]).running(&library);
    let jobs = lane_jobs();
    let refusals = judge.refusals(&json::parse(&catalog).unwrap(), &jobs)?;
    let kept = refusals
        .into_iter()
        .filter(|refusal| refusal.code != "gate-structure");
    Ok(kept
        .map(|refusal| {
            let (code, reason) = (refusal.code.to_owned(), refusal.reason.to_string());
            (refusal.record, code, reason)
        })
        .collect())
}

/// The refusals of the workspace `records` under [`PLACED`] in a checkout of [`PLACED_SOURCES`],
/// without the ones every catalog of this file's workflow draws: each one's code and reason.
fn placed(records: &[String]) -> Vec<(String, String)> {
    let inventory = json::parse(PLACED).unwrap();
    judged_in(&PLACED_SOURCES, &inventory, records)
        .into_iter()
        .filter(|(record, ..)| *record != Value::String(Text::from("qemu")))
        .map(|(_, code, reason)| (code, reason))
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
/// another crate's library and two of its integration target, which holds another job. Each is
/// admitted with a control whose violation its own target's function holds and no function of
/// the same path does in the holder's crate or in another target of its own crate, beside the
/// holder's own test and a test of the holder's second target, which that target's own file
/// holds: the library's plain function of the same path is no text of its control.
#[test]
fn a_cited_test_function_of_another_crate_s_required_target_is_admitted() {
    let tests = [
        "m::t",
        "m::u",
        "tools::alpha::tests::holds",
        "words::holds",
        "n::t",
        "runs",
        "both",
    ];
    let controls = [
        control("m::t", "assert!(true)"),
        control("m::u", "assert!(unit())"),
        control("tools::alpha::tests::holds", "assert!(alpha())"),
        control("words::holds", "assert!(words())"),
        control("n::t", "assert!(aux())"),
        control("runs", "assert!(service())"),
        control("both", "assert!(integration())"),
    ];
    let admitted = placed(&[cites("a", &tests, &controls)]);
    assert_eq!(admitted, Vec::<(String, String)>::new());
    let plain = [control("m::u", "fn u() {}")];
    let absent = "'fn u() {}' is absent from the attributes and body of m::u";
    let refused = [("missing-violation".to_owned(), absent.to_owned())];
    assert_eq!(placed(&[cites("a", &["m::u"], &plain)]), refused);
}

/// Each cited name stays refused. A name whose function in its own target is no `#[test]`
/// function or is absent is refused with the crate and target that list it, also where the
/// holder's crate or another target of its own crate holds a test of the name, and so is a name
/// of a target whose own name names no file. A name no required list holds is refused though a
/// test function of it stands in a listed target's sources or in the holder's, and so is a name a
/// registry row ignores, for its own target or for the holder's; these four are judged on this
/// file's inventory as written, which is no declaration's output. A control is refused whose
/// violation stands in another function than its own target's: in another target's, or in the
/// holder's function of the same path.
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
    let found = placed(&[cites("a", &["surrogate::t"], &[])]);
    let [(code, reason)] = &found[..] else {
        panic!("one refusal: {found:?}");
    };
    assert_eq!(code, "nonexistent-test");
    assert!(
        reason.starts_with(&format!("surrogate::t{head}")),
        "{reason}"
    );
    assert!(reason.ends_with(" of the aux sources"), "{reason}");
    let unplaced = [
        "words::unlisted",
        "m::spare",
        "words::skipped",
        "words::kept",
    ];
    let found = placed(&[cites("a", &unplaced, &[])]);
    let expected = [
        (
            "nonexistent-test",
            "words::unlisted is not in the inventory for job workspace",
        ),
        (
            "nonexistent-test",
            "m::spare is not in the inventory for job workspace",
        ),
        (
            "ignored-required-test",
            "words::skipped is a declared ignore",
        ),
        ("ignored-required-test", "words::kept is a declared ignore"),
    ];
    let expected = expected.map(|(code, reason)| (code.to_owned(), reason.to_owned()));
    assert_eq!(found, expected);
    let swapped = [
        ("words::holds", "assert!(alpha())"),
        ("tools::alpha::tests::holds", "assert!(words())"),
        ("runs", "assert!(aux())"),
        ("n::t", "assert!(service())"),
        ("both", "assert!(library())"),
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

/// An id that two committed lists hold, one of them outside the holder's crate, belongs to no
/// one target, whether the second list stands in the same crate or in the holder's: each
/// citation is refused once, and its control's violation is judged against no text. A test that
/// both holders list because a record of each one's job cites it stands in no committed list:
/// each record's citation is judged in its own holder's target, the second holder's at the root
/// of its integration target and not at the decoy in its crate's library. A record of a job that
/// no target holds cites a shared id and a name of the tools crate with no test function asked of
/// them, and two committed tests of the other holder, which that holder's target resolves: the
/// one that is a test there is admitted, and the one that is a plain function there is refused
/// though the crate's library holds a test of its name.
#[test]
fn a_cited_id_that_two_required_targets_list_is_refused_and_another_job_s_is_its_holder_s() {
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
    let own = [control("each::t", "assert!(holder())")];
    let others = [
        control("each::t", "assert!(other())"),
        control("each::t", "assert!(decoy())"),
    ];
    let other = record("c", "other", "[]", &format!("[{}]", others.join(", ")), "r");
    let unheld = record(
        "b",
        "nojob",
        r#"["words::plain", "shared::holds", "runs", "idles"]"#,
        "[]",
        "r",
    );
    let found = placed(&[cites("a", &["m::t", "runs"], &own), other, unheld]);
    let expected = [
        ("missing-job", "job 'other' is not a workflow job"),
        (
            "missing-violation",
            "'assert!(decoy())' is absent from the attributes and body of each::t",
        ),
        ("missing-job", "job 'nojob' is not a workflow job"),
        (
            "nonexistent-test",
            "words::plain is no #[test] fn under its module path in the target tools of the kestrike-tools sources",
        ),
        (
            "nonexistent-test",
            "shared::holds is listed by the required targets kestrike_tools of crate kestrike-tools and tools of crate kestrike-tools, and a cited test belongs to one target",
        ),
        (
            "nonexistent-test",
            "idles is no #[test] fn under its module path in the target service of the aux sources",
        ),
    ];
    let expected = expected.map(|(code, reason)| (code.to_owned(), reason.to_owned()));
    assert_eq!(found, expected);
}

/// The sources of the selector's planted inventory: the holder's crate `kernel` with its cited
/// test and the test of its second target `unit` in that target's own file, and the crate
/// `tools` with an empty library and the test of each of its two targets,
/// which are integration targets by their names.
const DECLARED_SOURCES: [(&str, &str); 7] = [
    ("crates/kernel/Cargo.toml", "[package]\nname = \"kernel\"\n"),
    (
        "crates/kernel/tests/unit.rs",
        "mod u {\n    #[test]\n    fn listed() {}\n}\n",
    ),
    (
        "crates/kernel/src/lib.rs",
        "mod k {\n    #[test]\n    fn cited() {}\n}\n",
    ),
    ("crates/tools/Cargo.toml", "[package]\nname = \"tools\"\n"),
    ("crates/tools/src/lib.rs", ""),
    (
        "crates/tools/tests/tools_lib.rs",
        "mod tools {\n    mod alpha {\n        mod tests {\n            #[test]\n            fn holds() {}\n        }\n    }\n}\n",
    ),
    (
        "crates/tools/tests/cases.rs",
        "mod words {\n    #[test]\n    fn holds() {\n        assert!(v())\n    }\n}\n",
    ),
];

/// The admission judges what the selector declares. With a required list on each target of
/// another crate, the declaration leaves the cited tests of that crate out of the holder's list,
/// and the admission finds each in its own target, the holder's cited test in the holder's crate
/// and the test a second target of the holder's crate lists in that target's own file. An ignore of
/// such a test for the holder's target leaves the declaration standing, and the admission refuses
/// the citation. Where a target of the other crate holds a second job whose record cites the
/// holder's test, the declaration lists that test for both holders, and the admission judges each
/// record in its own holder's target: the second holder's is an integration target, whose root
/// holds no such test.
#[test]
fn the_admission_judges_each_citation_where_the_declaration_places_it() {
    use crate::selector::other_crate_tests::{
        KERNEL, TOOLS, UNIT, inventory, loaded, record as cited, tests as listed,
    };
    let named = |found: Vec<(Value, String, String)>| -> Vec<(String, String, String)> {
        let ids = ["mixed", "tool", "second"].map(|id| Value::String(Text::from(id)));
        let of = found
            .into_iter()
            .filter(|(record, ..)| ids.contains(record));
        of.map(|(record, code, reason)| (json::line(&record), code, reason))
            .collect()
    };
    let row = |id: &str, code: &str, reason: &str| {
        let id = format!("\"{id}\"");
        (id, code.to_owned(), reason.to_owned())
    };
    let records = [
        cited("mixed", &["k::cited", "u::listed"], &["words::holds"]),
        cited("tool", &["tools::alpha::tests::holds"], &[]),
    ];
    let planted = inventory(KERNEL, UNIT, TOOLS);
    let declared = loaded(&planted, &[], &records).unwrap();
    assert_eq!(
        listed(&declared, "kernel", "kernel"),
        ["k::control", "k::cited"]
    );
    let found = named(judged_in(&DECLARED_SOURCES, &declared, &records));
    assert_eq!(found, []);
    let declared = loaded(&planted, &[("kernel", "words::holds")], &records).unwrap();
    let found = named(judged_in(&DECLARED_SOURCES, &declared, &records));
    let ignored = "words::holds is a declared ignore";
    assert_eq!(found, [row("mixed", "ignored-required-test", ignored)]);
    let jobbed = TOOLS.replace(
        r#""tests": ["words::holds"]"#,
        r#""tests": ["words::holds"], "catalog": "other""#,
    );
    let second = cited("second", &["k::cited"], &[]);
    let second = second.replace(r#""job": "workspace""#, r#""job": "other""#);
    let records = [records[0].clone(), second];
    let declared = loaded(&inventory(KERNEL, UNIT, &jobbed), &[], &records).unwrap();
    assert_eq!(
        listed(&declared, "kernel", "kernel"),
        ["k::control", "k::cited"]
    );
    assert_eq!(
        listed(&declared, "tools", "cases"),
        ["words::holds", "k::cited"]
    );
    let found = named(judged_in(&DECLARED_SOURCES, &declared, &records));
    let absent =
        "k::cited is no #[test] fn under its module path in the target cases of the tools sources";
    let expected = [
        row("second", "missing-job", "job 'other' is not a workflow job"),
        row("second", "nonexistent-test", absent),
    ];
    assert_eq!(found, expected);
}

/// The crate `k` holds the workspace job in its library. The crate `duo` requires tests of its
/// library, among them one that only its binary declares and one both of its roots declare by a
/// bare name, a test of a target of the library's sources, `tree_unit`, and tests of a target
/// `tool` that its manifest roots at the binary's root. The crate `kit` requires tests of four
/// integration targets, of which its manifest builds `cases` alone at `tests/cases.rs`. The crate
/// `bare` requires a test of its integration target `probe`.
const ROOTED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
  "duo": {"required": {"duo": {"tests": ["shelf::t", "bench::t", "bare"]},
                       "tree_unit": {"tests": ["x::t"]},
                       "tool": {"tests": ["bench::u", "lone::t"]}},
          "ignored": {}},
  "kit": {"required": {"cases": {"tests": ["c::t", "g::t", "fixed"]},
                       "launcher": {"tests": ["l::t"]},
                       "nested": {"tests": ["n::t"]},
                       "ghost": {"tests": ["q::t"]}},
          "ignored": {}},
  "bare": {"required": {"probe": {"tests": ["p::t"]}}, "ignored": {}}}}"#;

/// The sources of [`ROOTED`]. The library and the binary of `duo` each hold a module the other
/// lacks and a test `bare` with a body of its own, and the library holds `solo::t`, which no list
/// of [`ROOTED`] names. The file `tests/tree_unit.rs` is no target's
/// root, since the manifest roots `tree_unit` in the library, and holds a decoy of the library's
/// `x::t` with another body. The manifest of `kit` turns automatic discovery off, roots `cases`
/// at `tests/cases.rs` and, in a table written with literal strings, an indent and a comment,
/// `nested` at `tests/nested/main.rs`, and names neither `launcher` nor
/// `ghost`; a file stands at `tests/launcher.rs` and at `tests/nested.rs`, each with a test. The
/// root of `cases` holds a test whose `#[test]` an attribute over three lines follows, and a
/// test-shaped function inside a macro's definition. The crate `bare` holds a manifest and no
/// `src` entry.
const ROOTED_SOURCES: [(&str, &str); 13] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n}\n",
    ),
    (
        "crates/duo/Cargo.toml",
        "[package]\nname = \"duo\"\n\n[[test]]\nname = \"tree_unit\"\npath = \"src/lib.rs\"\n\n[[bin]]\nname = \"tool\"\npath = \"src/main.rs\"\n",
    ),
    (
        "crates/duo/src/lib.rs",
        "mod shelf {\n    #[test]\n    fn t() {\n        assert!(library())\n    }\n}\nmod solo {\n    #[test]\n    fn t() {\n        assert!(library())\n    }\n}\nmod lone {\n    #[test]\n    fn t() {\n        assert!(library())\n    }\n}\nmod x {\n    #[test]\n    fn t() {\n        assert!(tree())\n    }\n}\n\n#[test]\nfn bare() {\n    assert!(library())\n}\n",
    ),
    (
        "crates/duo/src/main.rs",
        "mod bench {\n    #[test]\n    fn t() {\n        assert!(binary())\n    }\n\n    #[test]\n    fn u() {\n        assert!(binary())\n    }\n}\n\n#[test]\nfn bare() {\n    assert!(binary())\n}\n\nfn main() {}\n",
    ),
    (
        "crates/duo/tests/tree_unit.rs",
        "mod x {\n    #[test]\n    fn t() {\n        assert!(decoy())\n    }\n}\n",
    ),
    (
        "crates/kit/Cargo.toml",
        "[package]\nname = \"kit\"\nautotests\t=\tfalse\n\n[[test]]\nname = \"cases\"\npath = \"tests/cases.rs\"\n\n[[test]]\n  name='nested'\n  path = 'tests/nested/main.rs' # its root\n",
    ),
    (
        "crates/kit/tests/cases.rs",
        "mod c {\n    #[test]\n    fn t() {\n        assert!(cases())\n    }\n}\nmod g {\n    #[test]\n    #[should_panic(\n        expected = \"the index lacks a file\"\n    )]\n    fn t() {\n        panic!()\n    }\n}\n\nmacro_rules! unused {\n    () => {\n        #[test]\n        fn fixed() {\n            assert!(template())\n        }\n    };\n}\n",
    ),
    (
        "crates/kit/tests/launcher.rs",
        "mod l {\n    #[test]\n    fn t() {\n        assert!(launcher())\n    }\n}\n",
    ),
    (
        "crates/kit/tests/nested.rs",
        "mod n {\n    #[test]\n    fn t() {\n        assert!(flat())\n    }\n}\n",
    ),
    (
        "crates/kit/tests/nested/main.rs",
        "mod n {\n    #[test]\n    fn t() {\n        assert!(nested())\n    }\n}\n",
    ),
    ("crates/bare/Cargo.toml", "[package]\nname = \"bare\"\n"),
    (
        "crates/bare/tests/probe.rs",
        "mod p {\n    #[test]\n    fn t() {\n        assert!(probe())\n    }\n}\n",
    ),
];

/// The refusals of the workspace `records` under [`ROOTED`] in a checkout of [`ROOTED_SOURCES`],
/// without the ones every catalog of this file's workflow draws: each one's code and reason.
fn rooted(records: &[String]) -> Vec<(String, String)> {
    let inventory = json::parse(ROOTED).unwrap();
    judged_in(&ROOTED_SOURCES, &inventory, records)
        .into_iter()
        .filter(|(record, ..)| *record != Value::String(Text::from("qemu")))
        .map(|(_, code, reason)| (code, reason))
        .collect()
}

/// A test another crate lists is read from the one root of the target that lists it. A library's
/// test is read from the crate's first root alone: a test that only the binary declares is
/// refused for the library, and a bare name both roots declare reads the library's function, so
/// the binary's text is no violation of it and does not blank it. A target of the library's
/// sources reads the library, and not a file of its name under `tests`, unless its manifest path
/// is the binary's root, which it then reads alone. An integration target is read where the
/// manifest builds it at `tests/<target>.rs`, also in a crate with no `src` entry: a target the
/// manifest does not build, though a file of its name stands, and a target the manifest roots
/// at another file are refused with that reason, and their controls are judged against no
/// text. A test whose `#[test]` an attribute over several lines follows is admitted, and the
/// attribute's words are text of its control. A test-shaped function inside a macro's
/// definition is no test function and has no text. An id that ends at a separator names
/// no function: listed and cited for the library, whose module of that path holds one test, it
/// is refused as no test function, and that one test's text is no text of its control. A crate
/// whose manifest is absent ends the judgment with the manifest's fault where its target is not
/// its library.
#[test]
fn a_test_another_crate_lists_is_read_from_the_one_root_of_its_target() {
    let tests = [
        "m::t", "shelf::t", "bare", "x::t", "p::t", "bench::u", "c::t", "g::t",
    ];
    let controls = [
        control("shelf::t", "assert!(library())"),
        control("bare", "assert!(library())"),
        control("x::t", "assert!(tree())"),
        control("p::t", "assert!(probe())"),
        control("bench::u", "assert!(binary())"),
        control("c::t", "assert!(cases())"),
        control("g::t", "the index lacks a file"),
    ];
    let admitted = rooted(&[cites("a", &tests, &controls)]);
    assert_eq!(admitted, Vec::<(String, String)>::new());
    let controls = [
        control("bare", "assert!(binary())"),
        control("x::t", "assert!(decoy())"),
        control("g::t", "the index holds each file"),
        control("fixed", "assert!(template())"),
    ];
    let found = rooted(&[cites("a", &["bench::t", "lone::t"], &controls)]);
    let expected = [
        (
            "nonexistent-test",
            "bench::t is no #[test] fn under its module path in the target duo of the duo sources",
        ),
        (
            "nonexistent-test",
            "lone::t is no #[test] fn under its module path in the target tool of the duo sources",
        ),
        (
            "nonexistent-test",
            "fixed is no #[test] fn under its module path in the target cases of the kit sources",
        ),
        (
            "missing-violation",
            "'assert!(binary())' is absent from the attributes and body of bare",
        ),
        (
            "missing-violation",
            "'assert!(decoy())' is absent from the attributes and body of x::t",
        ),
        (
            "missing-violation",
            "'the index holds each file' is absent from the attributes and body of g::t",
        ),
        (
            "missing-violation",
            "'assert!(template())' is absent from the attributes and body of fixed",
        ),
    ];
    let expected = expected.map(|(code, reason)| (code.to_owned(), reason.to_owned()));
    assert_eq!(found, expected);
    let controls = [
        control("l::t", "assert!(launcher())"),
        control("n::t", "assert!(flat())"),
        control("q::t", "x"),
    ];
    let found = rooted(&[cites("a", &[], &controls)]);
    let expected = [
        "l::t is listed for the target launcher of crate kit, and the manifest of kit builds no \
         test target launcher at tests/launcher.rs",
        "n::t is listed for the target nested of crate kit, and the manifest of kit roots nested \
         at tests/nested/main.rs, and a cited test is read from tests/nested.rs alone",
        "q::t is listed for the target ghost of crate kit, and the manifest of kit builds no test \
         target ghost at tests/ghost.rs",
    ];
    let expected = expected.map(|reason| ("nonexistent-test".to_owned(), reason.to_owned()));
    assert_eq!(found, expected);
    let ended = ROOTED.replace(
        r#""bench::t", "bare"]"#,
        r#""bench::t", "bare", "shelf::"]"#,
    );
    assert_ne!(ended, ROOTED);
    let cited = cites("a", &[], &[control("shelf::", "assert!(library())")]);
    let found = judged_in(&ROOTED_SOURCES, &json::parse(&ended).unwrap(), &[cited]);
    let found: Vec<(&str, &str)> = found
        .iter()
        .filter(|(record, ..)| *record == Value::String(Text::from("a")))
        .map(|(_, code, reason)| (code.as_str(), reason.as_str()))
        .collect();
    let expected = [
        (
            "nonexistent-test",
            "shelf:: is no #[test] fn under its module path in the target duo of the duo sources",
        ),
        (
            "missing-violation",
            "'assert!(library())' is absent from the attributes and body of shelf::",
        ),
    ];
    assert_eq!(found, expected);
    let unlisted: Vec<(&str, &str)> = ROOTED_SOURCES
        .iter()
        .filter(|(name, _)| *name != "crates/bare/Cargo.toml")
        .copied()
        .collect();
    let inventory = json::parse(ROOTED).unwrap();
    let fault = judging(&unlisted, &inventory, &[cites("a", &["p::t"], &[])]).unwrap_err();
    assert_eq!(fault.class(), "FileNotFoundError", "{fault}");
    assert!(
        fault.to_string().contains("crates/bare/Cargo.toml"),
        "{fault}"
    );
}

/// Crate `k` supplies the workspace catalog entry. A case replaces `TARGET` with a target from
/// crate `far`.
const FAR: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
  "far": {"required": {"TARGET": {"tests": ["c::t"]}}, "ignored": {}}}}"#;

fn declaring(call: &str) -> String {
    format!("mod c {{\n    #[test]\n    fn t() {{\n        assert!({call}())\n    }}\n}}\n")
}

fn far(target: &str, files: &[(&str, &str)], call: &str) -> Result<Vec<(String, String)>, Fault> {
    let named: Vec<(String, &str)> = files
        .iter()
        .map(|(name, text)| (format!("crates/far/{name}"), *text))
        .collect();
    let mut sources = ROOTED_SOURCES[..2].to_vec();
    sources.extend(named.iter().map(|(name, text)| (name.as_str(), *text)));
    let inventory = json::parse(&FAR.replace("TARGET", target)).unwrap();
    let control = control("c::t", &format!("assert!({call}())"));
    let found = judging(&sources, &inventory, &[cites("a", &[], &[control])])?;
    let own = found
        .into_iter()
        .filter(|(record, ..)| *record == Value::String(Text::from("a")));
    Ok(own.map(|(_, code, reason)| (code, reason)).collect())
}

fn unrooted(target: &str, words: &str) -> Result<Vec<(String, String)>, Fault> {
    let listed = format!("c::t is listed for the target {target} of crate far");
    let reason = format!("{listed}, and the manifest of far {words}");
    Ok(vec![("nonexistent-test".to_owned(), reason)])
}

fn lacking(call: &str) -> Result<Vec<(String, String)>, Fault> {
    let reason = format!("'assert!({call}())' is absent from the attributes and body of c::t");
    Ok(vec![("missing-violation".to_owned(), reason)])
}

#[test]
fn a_table_header_roots_its_target_in_each_form_toml_gives_it() {
    let spelled = "\u{feff}[ package ] # the package\nname = \"kit\"\nautotests = false\n\n\
                   [[test]] # the cases\nname = \"cases\"\npath = \"tests/cases.rs\"\n\n\
                   [[ test ]] # a nested root\nname = 'nested'\npath = 'tests/nested/main.rs'\n";
    let inventory = json::parse(ROOTED).unwrap();
    let judged = |manifest: &str, records: &[String]| -> Vec<(String, String)> {
        let sources: Vec<(&str, &str)> = ROOTED_SOURCES
            .iter()
            .map(|&(name, text)| match name {
                "crates/kit/Cargo.toml" => (name, manifest),
                _ => (name, text),
            })
            .collect();
        judged_in(&sources, &inventory, records)
            .into_iter()
            .filter(|(record, ..)| *record == Value::String(Text::from("a")))
            .map(|(_, code, reason)| (code, reason))
            .collect()
    };
    let built = [cites(
        "a",
        &["c::t"],
        &[control("c::t", "assert!(cases())")],
    )];
    assert_eq!(judged(spelled, &built), []);
    let controls = [
        control("l::t", "assert!(launcher())"),
        control("n::t", "assert!(flat())"),
        control("q::t", "x"),
    ];
    let unbuilt = [cites("a", &[], &controls)];
    let launcher = "l::t is listed for the target launcher of crate kit, and the manifest of kit \
                    builds no test target launcher at tests/launcher.rs";
    let nested = "n::t is listed for the target nested of crate kit, and the manifest of kit \
                  roots nested at tests/nested/main.rs, and a cited test is read from \
                  tests/nested.rs alone";
    let ghost = "q::t is listed for the target ghost of crate kit, and the manifest of kit builds \
                 no test target ghost at tests/ghost.rs";
    let refused = |reasons: &[&str]| -> Vec<(String, String)> {
        let reasons = reasons.iter();
        reasons
            .map(|reason| ("nonexistent-test".to_owned(), (*reason).to_owned()))
            .collect()
    };
    assert_eq!(
        judged(spelled, &unbuilt),
        refused(&[launcher, nested, ghost])
    );
    let discovering = spelled.replace("autotests = false\n", "edition = \"2024\"\n");
    assert_ne!(discovering, spelled);
    assert_eq!(judged(&discovering, &unbuilt), refused(&[nested, ghost]));
}

#[test]
fn a_table_that_declares_no_test_or_binary_target_roots_none() {
    let lookalikes = "\n[package.metadata.audit]\nname = \"probe\"\npath = \"src/main.rs\"\n\n\
                      [[example]]\nname = \"probe\"\npath = \"src/main.rs\"\n\n\
                      [[bench]]\nname = \"probe\"\npath = \"src/main.rs\"\n\n\
                      [dependencies.helper]\nname = \"probe\"\npath = \"src/main.rs\"\n";
    let (binary, integration) = (declaring("binary"), declaring("integration"));
    let declared = format!(
        "[package]\nname = \"far\"\n\n[[test]]\nname = \"probe\"\npath = \
         \"tests/probe.rs\"\n{lookalikes}"
    );
    let files = [
        ("Cargo.toml", declared.as_str()),
        ("src/main.rs", binary.as_str()),
        ("tests/probe.rs", integration.as_str()),
    ];
    assert_eq!(far("probe", &files, "integration"), Ok(Vec::new()));
    assert_eq!(far("probe", &files, "binary"), lacking("binary"));
    let undeclared = format!("[package]\nname = \"far\"\nautotests = false\n{lookalikes}");
    let files = [("Cargo.toml", undeclared.as_str()), files[1], files[2]];
    let unbuilt = unrooted("probe", "builds no test target probe at tests/probe.rs");
    for call in ["integration", "binary"] {
        assert_eq!(far("probe", &files, call), unbuilt, "{call}");
    }
}

#[test]
fn a_manifest_path_names_the_flat_root_by_its_components() {
    let manifest = |path: &str| {
        let package = "[package]\nname = \"far\"\nautotests = false\n";
        format!("{package}\n[[test]]\nname = \"probe\"\npath = {path}\n")
    };
    let flat = declaring("flat");
    let judged = |path: &str, call: &str| {
        let manifest = manifest(path);
        let files = [
            ("Cargo.toml", manifest.as_str()),
            ("tests/probe.rs", flat.as_str()),
        ];
        far("probe", &files, call)
    };
    let same = [
        r#""./tests/probe.rs""#,
        r#""tests//probe.rs""#,
        r#""tests/./probe.rs""#,
        r#""tests\u002Fprobe.rs""#,
        "'tests/probe.rs'",
    ];
    for path in same {
        assert_eq!(judged(path, "flat"), Ok(Vec::new()), "{path}");
        assert_eq!(judged(path, "other"), lacking("other"), "{path}");
    }
    let other = [
        "/tests/probe.rs",
        "tests/../tests/probe.rs",
        "tests/probe.rs/",
        "tests/probe.rs/.",
        "tests/nested/main.rs",
    ];
    for path in other {
        let words =
            format!("roots probe at {path}, and a cited test is read from tests/probe.rs alone");
        let written = format!("\"{path}\"");
        assert_eq!(judged(&written, "flat"), unrooted("probe", &words));
    }
}

#[test]
fn a_manifest_the_reader_cannot_read_as_a_package_ends_the_judgment() {
    let flat = declaring("flat");
    let unread = [
        "[package\n",
        "name = \"far\"\n",
        "package = \"far\"\n",
        "[package]\n",
        "[package]\nname = \"far\"\nautotests = \"false\"\n",
        "test = [\"probe\"]\n\n[package]\nname = \"far\"\n",
        "[package]\nname = \"far\"\n\n[test]\nname = \"probe\"\n",
        "[package]\nname = \"far\"\n\n[[test]]\nname = 5\n",
        "[package]\nname = \"far\"\n\n[[bin]]\npath = \"src/main.rs\"\n",
    ];
    for manifest in unread {
        let files = [("Cargo.toml", manifest), ("tests/probe.rs", flat.as_str())];
        let fault = far("probe", &files, "flat").unwrap_err();
        assert_eq!(fault.class(), "ValueError", "{manifest:?}: {fault}");
        let words = fault.to_string();
        assert!(words.contains("crates/far/Cargo.toml: "), "{words}");
    }
}

#[test]
fn a_root_cargo_infers_at_the_nested_file_is_refused_with_that_file_s_path() {
    let open = "[package]\nname = \"far\"\n";
    let pathless = "[package]\nname = \"far\"\nautotests = false\n\n[[test]]\nname = \"probe\"\n";
    let (flat, nested) = (declaring("flat"), declaring("nested"));
    let elsewhere = unrooted(
        "probe",
        "roots probe at tests/probe/main.rs, and a cited test is read from tests/probe.rs alone",
    );
    let both = unrooted(
        "probe",
        "leaves probe to tests/probe.rs and tests/probe/main.rs, which both stand",
    );
    for manifest in [open, pathless] {
        let files = [
            ("Cargo.toml", manifest),
            ("tests/probe/main.rs", nested.as_str()),
        ];
        assert_eq!(far("probe", &files, "nested"), elsewhere, "{manifest}");
        let files = [files[0], files[1], ("tests/probe.rs", flat.as_str())];
        for call in ["flat", "nested"] {
            assert_eq!(far("probe", &files, call), both, "{manifest} {call}");
        }
        let files = [files[0], files[2]];
        assert_eq!(far("probe", &files, "flat"), Ok(Vec::new()), "{manifest}");
    }
}

#[test]
fn a_library_place_of_another_crate_is_read_where_the_manifest_roots_the_library() {
    let (library, binary, actual) = (
        declaring("library"),
        declaring("binary"),
        declaring("actual"),
    );
    let package = "[package]\nname = \"far\"\n";
    let plain = format!("{package}\n[lib]\ndoctest = false\n");
    let spelled = format!("{package}\n[lib]\nname = \"far\"\npath = \"./src/lib.rs\"\n");
    for manifest in [package, plain.as_str(), spelled.as_str()] {
        let files = [("Cargo.toml", manifest), ("src/lib.rs", library.as_str())];
        assert_eq!(far("far", &files, "library"), Ok(Vec::new()), "{manifest}");
        assert_eq!(
            far("far", &files, "binary"),
            lacking("binary"),
            "{manifest}"
        );
    }
    let files = [("Cargo.toml", package), ("src/main.rs", binary.as_str())];
    assert_eq!(far("far", &files, "binary"), Ok(Vec::new()));
    let moved = format!("{package}\n[lib]\npath = \"src/actual.rs\"\n");
    let renamed = format!("{package}\n[lib]\nname = \"core\"\n");
    let taken = format!("{renamed}\n[[test]]\nname = \"far\"\npath = \"tests/far.rs\"\n");
    let other = "[package]\nname = \"near\"\n";
    let twice = format!("{package}\n[[test]]\nname = \"far\"\npath = \"tests/far.rs\"\n");
    let refused = [
        (moved.as_str(), "roots its library at src/actual.rs"),
        (renamed.as_str(), "names its library core"),
        (taken.as_str(), "names its library core"),
        (other, "names its package near"),
        (
            twice.as_str(),
            "declares the target far more than once: its library and the [[test]] table far at \
             tests/far.rs",
        ),
    ];
    for (manifest, words) in refused {
        let files = [
            ("Cargo.toml", manifest),
            ("src/lib.rs", library.as_str()),
            ("src/actual.rs", actual.as_str()),
            ("tests/far.rs", actual.as_str()),
        ];
        for call in ["library", "actual"] {
            assert_eq!(
                far("far", &files, call),
                unrooted("far", words),
                "{manifest}"
            );
        }
    }
    let fault = far("far", &[("src/lib.rs", library.as_str())], "library").unwrap_err();
    assert_eq!(fault.class(), "FileNotFoundError", "{fault}");
    assert!(
        fault.to_string().contains("crates/far/Cargo.toml"),
        "{fault}"
    );
}

/// A target whose table names a file directly in `src` is read from that file: its own root
/// answers for a cited test and for the control's text, and the library's function of the same
/// path does not. With no such file the test is no test of the target. A table that names
/// `src/lib.rs` reads the library's root.
#[test]
fn a_target_at_another_file_of_src_is_read_from_its_own_file() {
    let (library, unit) = (declaring("library"), declaring("unit"));
    let manifest =
        "[package]\nname = \"far\"\n\n[[test]]\nname = \"unit\"\npath = \"src/unit.rs\"\n";
    let files = [
        ("Cargo.toml", manifest),
        ("src/lib.rs", library.as_str()),
        ("src/unit.rs", unit.as_str()),
    ];
    assert_eq!(far("unit", &files, "unit"), Ok(Vec::new()));
    assert_eq!(far("unit", &files, "library"), lacking("library"));
    let absent =
        "c::t is no #[test] fn under its module path in the target unit of the far sources";
    let found = far("unit", &files[..2], "library").unwrap();
    assert_eq!(found[0], ("nonexistent-test".to_owned(), absent.to_owned()));
    let rooted = manifest.replace("src/unit.rs", "src/lib.rs");
    let files = [("Cargo.toml", rooted.as_str()), files[1], files[2]];
    assert_eq!(far("unit", &files, "library"), Ok(Vec::new()));
    assert_eq!(far("unit", &files, "unit"), lacking("unit"));
}

/// The catalog's admission judges a control by the function that the compiler builds, or refuses
/// it, in each source form of the rows that the strict read is held to. A control on the text that
/// the compiler does not apply is admitted in none of the crates. A control on the compiler's
/// text draws no refusal where the read gives the function, and is refused with its citation where
/// it takes none. A read that ends in a fault ends the judgment with the fault's words and its
/// file, whatever the control says.
#[test]
fn a_control_on_a_text_the_compiler_does_not_apply_is_admitted_in_no_source_form() {
    for row in rows() {
        let (target, table) = match row.start {
            Start::Binary => ("tool", String::new()),
            Start::Target(target) => (target, String::new()),
            Start::Source(file) => {
                let name = file.trim_end_matches(".rs");
                let table = format!("\n[[test]]\nname = \"{name}\"\npath = \"src/{file}\"\n");
                (name, table)
            }
            Start::Library => ("far", String::new()),
        };
        // The binary has a name of its own: Cargo gives an inferred one the library's.
        let binary = if row.files.iter().any(|(file, _)| *file == "src/main.rs") {
            "\n[[bin]]\nname = \"tool\"\npath = \"src/main.rs\"\n"
        } else {
            ""
        };
        let manifest = format!("[package]\nname = \"far\"\nedition = \"2024\"\n{binary}{table}");
        let named: Vec<(String, &str)> = row
            .files
            .iter()
            .map(|(file, text)| (format!("crates/far/{file}"), text.as_str()))
            .chain([("crates/far/Cargo.toml".to_owned(), manifest.as_str())])
            .collect();
        let mut sources = ROOTED_SOURCES[..2].to_vec();
        sources.extend(named.iter().map(|(file, text)| (file.as_str(), *text)));
        let inventory = FAR.replace("TARGET", target).replace("c::t", row.id);
        let inventory = json::parse(&inventory).unwrap();
        let form = &row.form;
        for violation in ["decoy", "built"] {
            let records = [cites("a", &[row.id], &[control(row.id, violation)])];
            match (judging(&sources, &inventory, &records), row.strict) {
                (Err(fault), Strict::Fault(file, words)) => {
                    let fault = fault.to_string();
                    let named = fault.contains(&format!("/crates/far/{file}"));
                    assert!(named && fault.contains(words), "{form}: {fault}");
                }
                (Ok(found), Strict::Built | Strict::Absent) => {
                    let found = of_record(&found, "a");
                    let codes: BTreeSet<&str> = found.iter().map(|(code, _)| &**code).collect();
                    let expected: &[&str] = match (row.strict, violation) {
                        (Strict::Built, "built") => &[],
                        (Strict::Built, _) => &["missing-violation"],
                        _ => &["missing-violation", "nonexistent-test"],
                    };
                    assert!(codes.iter().eq(expected), "{form}, {violation}: {found:?}");
                }
                (found, strict) => panic!("{form}: {strict:?} is stated, and it is {found:?}"),
            }
        }
    }
}

/// A test has one definition for each architecture, and one of the two stands behind an include
/// whose name the crate can give to another macro. No answer on the other definition stands for
/// the test: the read of the build that holds the include ends in a fault with the root's path. A
/// build that no definition reaches is passed over, and the control is judged on the other's text.
#[test]
fn a_definition_behind_an_include_of_an_unclear_name_refuses_the_control_of_every_build() {
    let held = "#[cfg(target_arch = \"x86_64\")]\nmod m {\n    #[should_panic(expected = \"one\")]\n    #[test]\n    fn t() {\n        panic!(\"one\")\n    }\n}\n";
    let behind = "#[cfg(target_arch = \"aarch64\")]\nmod m {\n    include!(\"cases.rs\");\n}\n";
    let cases = "#[should_panic(expected = \"two\")]\n#[test]\nfn t() {\n    panic!(\"two\")\n}\n";
    let inventory = FAR.replace("TARGET", "far").replace("c::t", "m::t");
    let inventory = json::parse(&inventory).unwrap();
    let judged = |root: &str| {
        let mut sources = ROOTED_SOURCES[..2].to_vec();
        sources.extend([
            (
                "crates/far/Cargo.toml",
                "[package]\nname = \"far\"\nedition = \"2024\"\n",
            ),
            ("crates/far/src/lib.rs", root),
            ("crates/far/src/cases.rs", cases),
        ]);
        let records = [cites("a", &["m::t"], &[control("m::t", "one")])];
        judging(&sources, &inventory, &records).map(|found| of_record(&found, "a"))
    };
    let fault = judged(&format!("{held}{behind}")).unwrap_err().to_string();
    let words = "the root includes a file by another call than `::core::include!`";
    assert!(
        fault.contains(words) && fault.contains("/crates/far/src/lib.rs"),
        "{fault}"
    );
    assert_eq!(judged(held).unwrap(), []);
}

/// A test has one definition for each architecture, each with a text of its own. The second stands in
/// the file of a cooked path with an escape or under attributes whose `#` stands apart from the `[`,
/// where the lookup does not read it, in a file that a call of another form than the splice's
/// includes, as the function alone or with its module, or under a raw name, which libtest lists
/// without its `r#`. Or it is a test by another attribute than `#[test]`, or its header or its
/// module's stands where the lookup sees none. The compiler builds each as the test `m::t` that
/// holds to `two`. The
/// build that holds it is no build that lacks the test, so the first definition's text stands for no
/// control. A module that the second build holds with no such test leaves the first text standing, and
/// so does a function of the name there with no attribute but a `cfg`.
#[test]
fn a_definition_that_the_lookup_does_not_read_refuses_the_control_on_another_build_s_text() {
    let held = "#[cfg(target_arch = \"x86_64\")]\nmod m {\n    #[should_panic(expected = \"one\")]\n    #[test]\n    fn t() {\n        panic!(\"one\")\n    }\n}\n#[cfg(target_arch = \"aarch64\")]\n";
    let cases = "#[should_panic(expected = \"two\")]\n#[test]\nfn t() {\n    panic!(\"two\")\n}\n";
    let raw = cases.replace("fn t()", "fn r#t()");
    let apart = cases.replace("#[", "# [");
    let inventory = FAR.replace("TARGET", "far").replace("c::t", "m::t");
    let inventory = json::parse(&inventory).unwrap();
    let within = format!("mod m {{\n{cases}}}\n");
    let by = |attribute: &str| format!("mod m {{\n{}}}\n", cases.replace("#[test]", attribute));
    let line = cases.replace('\n', " ");
    let judged = |second: &str| {
        let root = format!("{held}{second}");
        let mut sources = ROOTED_SOURCES[..2].to_vec();
        sources.extend([
            (
                "crates/far/Cargo.toml",
                "[package]\nname = \"far\"\nedition = \"2024\"\n",
            ),
            ("crates/far/src/lib.rs", root.as_str()),
            ("crates/far/src/cases.rs", cases),
            ("crates/far/src/held.rs", within.as_str()),
        ]);
        let records = [cites("a", &["m::t"], &[control("m::t", "one")])];
        of_record(&judging(&sources, &inventory, &records).unwrap(), "a")
    };
    for second in [
        "#[path = \"c\\x61ses.rs\"]\nmod m;\n".to_owned(),
        "mod m {\n    ::core::include! (\"cases.rs\");\n}\n".to_owned(),
        "::core::include! (\"held.rs\");\n".to_owned(),
        format!("mod m {{\n{apart}}}\n"),
        format!("mod m {{\n{raw}}}\n"),
        by("#[cfg_attr(all(), test)]"),
        by("#[cfg(all())]\n#[cfg_attr(target_arch = \"aarch64\", test)]"),
        by("#[::core::prelude::v1::test]"),
        by("#[r#test]"),
        by("#[ test ]"),
        by("#[check]").replace("mod m {", "mod m {\nuse core::prelude::v1::test as check;"),
        within.replace("fn t()", "extern \"Rust\" fn t()"),
        format!("mod m {{\nfn u() {{}} {line}\n}}\n"),
        format!("mod n {{}} #[cfg(target_arch = \"aarch64\")] {within}"),
    ] {
        let codes: Vec<String> = judged(&second).into_iter().map(|(code, _)| code).collect();
        assert_eq!(codes, ["missing-violation"], "{second}");
    }
    assert_eq!(judged("mod m {}\n"), []);
    assert_eq!(judged("mod m {\n#[cfg(all())]\nfn t() {}\n}\n"), []);
}

/// A test has one definition for each architecture, and the two have one own text and two readable
/// expected texts: each `should_panic` stands ahead of a blank line, which parts it from the item's
/// own run. No one text is the test's in the lane, so a control on either is refused for that
/// reason, though the own text of both holds each. Two definitions that expect one text admit it.
#[test]
fn two_builds_that_expect_two_panic_texts_over_one_own_text_leave_the_control_unreadable() {
    let definition = |arch: &str, text: &str| {
        format!(
            "#[cfg(target_arch = \"{arch}\")]\nmod m {{\n#[should_panic(expected = \"{text}\")]\n\n#[test]\nfn t() {{\n    panic!(\"one two\")\n}}\n}}\n"
        )
    };
    let inventory = FAR.replace("TARGET", "far").replace("c::t", "m::t");
    let inventory = json::parse(&inventory).unwrap();
    let judged = |second: &str, violation: &str| {
        let root = definition("x86_64", "one") + &definition("aarch64", second);
        let mut sources = ROOTED_SOURCES[..2].to_vec();
        sources.extend([
            (
                "crates/far/Cargo.toml",
                "[package]\nname = \"far\"\nedition = \"2024\"\n",
            ),
            ("crates/far/src/lib.rs", root.as_str()),
        ]);
        let records = [cites("a", &["m::t"], &[control("m::t", violation)])];
        of_record(&judging(&sources, &inventory, &records).unwrap(), "a")
    };
    assert_eq!(judged("one", "one"), []);
    for violation in ["one", "two"] {
        let found = judged("two", violation);
        let [(code, reason)] = &found[..] else {
            panic!("{found:?}")
        };
        assert_eq!(code, "missing-violation");
        let words = "or differs between the places of the function";
        assert!(reason.contains(words), "{reason}");
    }
}

fn held(files: &[(&str, &str)], call: &str) -> Result<Vec<(String, String)>, Fault> {
    let named: Vec<(String, &str)> = files
        .iter()
        .map(|(name, text)| (format!("crates/far/{name}"), *text))
        .collect();
    let mut sources = ROOTED_SOURCES[..2].to_vec();
    sources.extend(named.iter().map(|(name, text)| (name.as_str(), *text)));
    let holding = FAR.replace(
        r#""TARGET": {"tests""#,
        r#""probe": {"catalog": "other", "tests""#,
    );
    assert_ne!(holding, FAR);
    let inventory = json::parse(&holding).unwrap();
    let control = control("c::t", &format!("assert!({call}())"));
    let cited = record("o", "other", "[]", &format!("[{control}]"), "r");
    let found = judging(&sources, &inventory, &[cited])?;
    let source = ["nonexistent-test", "missing-violation"];
    let own = found.into_iter().filter(|(record, code, _)| {
        *record == Value::String(Text::from("o")) && source.contains(&code.as_str())
    });
    Ok(own.map(|(_, code, reason)| (code, reason)).collect())
}

#[test]
fn a_holder_s_target_the_manifest_does_not_build_under_tests_is_refused() {
    let (flat, nested) = (declaring("flat"), declaring("nested"));
    let package = "[package]\nname = \"far\"\nautotests = false\n";
    let built = format!("{package}\n[[test]]\nname = \"probe\"\npath = \"tests/probe.rs\"\n");
    let files = [
        ("Cargo.toml", built.as_str()),
        ("tests/probe.rs", flat.as_str()),
    ];
    assert_eq!(held(&files, "flat"), Ok(Vec::new()));
    assert_eq!(held(&files, "other"), lacking("other"));
    let files = [("Cargo.toml", package), files[1]];
    let unbuilt = unrooted("probe", "builds no test target probe at tests/probe.rs");
    for call in ["flat", "other"] {
        assert_eq!(held(&files, call), unbuilt, "{call}");
    }
    let moved = built.replace("tests/probe.rs", "tests/probe/main.rs");
    let files = [
        ("Cargo.toml", moved.as_str()),
        files[1],
        ("tests/probe/main.rs", nested.as_str()),
    ];
    let elsewhere = unrooted(
        "probe",
        "roots probe at tests/probe/main.rs, and a cited test is read from tests/probe.rs alone",
    );
    for call in ["flat", "nested"] {
        assert_eq!(held(&files, call), elsewhere, "{call}");
    }
}

#[test]
fn a_holder_s_target_that_is_no_library_is_read_from_its_one_root() {
    let (library, unit) = (declaring("library"), declaring("unit"));
    let binary = format!("{}\nfn main() {{}}\n", declaring("binary"));
    let absent = |call: &str| {
        let reason =
            "c::t is no #[test] fn under its module path in the target probe of the far sources";
        let mut found = vec![("nonexistent-test".to_owned(), reason.to_owned())];
        found.extend(lacking(call).unwrap());
        Ok(found)
    };
    let package = "[package]\nname = \"far\"\n";
    let table = |kind: &str, path: &str| {
        format!("{package}\n[[{kind}]]\nname = \"probe\"\npath = \"{path}\"\n")
    };
    let tested = [
        ("src/lib.rs", library.as_str()),
        ("src/main.rs", "fn main() {}\n"),
    ];
    let run = [
        ("src/lib.rs", "pub fn helper() {}\n"),
        ("src/main.rs", binary.as_str()),
    ];
    for kind in ["bin", "test"] {
        let manifest = table(kind, "src/main.rs");
        let files = [("Cargo.toml", manifest.as_str()), tested[0], tested[1]];
        assert_eq!(held(&files, "library"), absent("library"), "{kind}");
        let files = [("Cargo.toml", manifest.as_str()), run[0], run[1]];
        assert_eq!(held(&files, "binary"), Ok(Vec::new()), "{kind}");
    }
    let manifest = table("test", "src/lib.rs");
    let files = [("Cargo.toml", manifest.as_str()), run[0], run[1]];
    assert_eq!(held(&files, "binary"), absent("binary"));
    let files = [("Cargo.toml", manifest.as_str()), tested[0], tested[1]];
    assert_eq!(held(&files, "library"), Ok(Vec::new()));
    let manifest = table("test", "src/unit.rs");
    let files = [
        ("Cargo.toml", manifest.as_str()),
        tested[0],
        ("src/unit.rs", unit.as_str()),
    ];
    // A holder at another file of `src` is read from that file: its own root answers, and the
    // library's function of the same path does not.
    assert_eq!(held(&files, "unit"), Ok(Vec::new()));
    assert_eq!(held(&files, "library"), lacking("library"));
}

/// The source reader refuses the crate name `*`, and a required target's crate is one named
/// directory. An ordinary crate of that name that requires tests ends the judgment with a fault, so
/// its list places no test: the cited test is a test of the library of `duo` with the control's
/// text, and no other list names it. An entry of that name that requires nothing places
/// nothing and is passed over, whether it holds no `required` member or a map that names no
/// target. A `required` member that is no map is the fault it is for any crate.
#[test]
fn a_crate_named_by_a_star_places_no_test() {
    let starred = ROOTED.replace(
        r#""bare": {"required": {"probe": {"tests": ["p::t"]}}"#,
        r#""*": {"required": {"*": {"tests": ["solo::t"]}}"#,
    );
    assert_ne!(starred, ROOTED);
    let inventory = json::parse(&starred).unwrap();
    let records = [cites(
        "a",
        &["solo::t"],
        &[control("solo::t", "assert!(library())")],
    )];
    let fault = judging(&ROOTED_SOURCES, &inventory, &records).unwrap_err();
    assert_eq!(fault.class(), "ValueError", "{fault}");
    assert!(fault.to_string().contains("'*'"), "{fault}");
    let bare = r#""bare": {"required": {"probe": {"tests": ["p::t"]}}, "ignored": {}}"#;
    for starred in [
        r#""*": {"ignored": {}}"#,
        r#""*": {"required": {}, "ignored": {}}"#,
    ] {
        let unrequired = ROOTED.replace(bare, starred);
        assert_ne!(unrequired, ROOTED);
        let inventory = json::parse(&unrequired).unwrap();
        let found = judged_in(&ROOTED_SOURCES, &inventory, &[cites("a", &["m::t"], &[])]);
        let found: Vec<&(Value, String, String)> = found
            .iter()
            .filter(|(record, ..)| *record == Value::String(Text::from("a")))
            .collect();
        assert!(found.is_empty(), "{starred}: {found:?}");
    }
    for krate in ["*", "bare"] {
        let unread = ROOTED.replace(bare, &format!(r#""{krate}": {{"required": null}}"#));
        assert_ne!(unread, ROOTED);
        let inventory = json::parse(&unread).unwrap();
        let fault = judging(&ROOTED_SOURCES, &inventory, &[cites("a", &["m::t"], &[])]);
        assert_eq!(fault.unwrap_err().class(), "AttributeError", "{krate}");
    }
}

/// A `tlc` control is judged against the declared outcome of its runner's case, whether another
/// crate's list or a holder places the test, two targets share it or no rule places it, and
/// never against a Rust function: the planted library holds a function of the case's name whose
/// body the outcome lacks, which a control of a job that reads Rust source is judged against at
/// the same place. A test two targets share has no text for such a job.
#[test]
fn a_tlc_control_is_judged_against_its_case_s_outcome_wherever_its_test_is_placed() {
    // The planted function carries the case's name, so the case is one whose name is a Rust
    // identifier: a placed read takes no other name.
    let named = |name: &str| {
        let mut letters = name.chars();
        letters
            .next()
            .is_some_and(|first| first.is_ascii_lowercase())
            && letters.all(|letter| letter.is_ascii_alphanumeric() || letter == '_')
    };
    let mut cases = crate::tla_check::cases().into_iter();
    let case = cases.find(|case| named(&case.name)).unwrap();
    let function = format!("#[test]\nfn {}() {{\n    planted()\n}}\n", case.name);
    let top = Scratch::new("catalog-tlc-placed");
    let source = top.0.join("crates/aux/src");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("lib.rs"), function).unwrap();
    let manifest = "[package]\nname = \"aux\"\n";
    fs::write(top.0.join("crates/aux/Cargo.toml"), manifest).unwrap();
    let quint = listing(&top, "[]");
    let inventory = json::parse(INVENTORY).unwrap();
    let declaration = QuintDeclaration::new(&top.0);
    let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
    let (krate, name) = (Text::from("aux"), Text::from(case.name.as_str()));
    let place = Place {
        krate: &krate,
        target: &krate,
    };
    let outcome = Some(Text::from(case.expected.clone()));
    let placements = [
        Resolved::Target(place),
        Resolved::Holder(place),
        Resolved::Library(Some(&krate)),
        Resolved::Shared(place, place),
        Resolved::Lane(place),
        Resolved::Case,
        Resolved::Unplaced,
    ];
    for resolved in placements {
        let text = judge.resolved_text(&name, "tlc", resolved, PLAIN).unwrap();
        assert_eq!(text, outcome);
    }
    let shared = Resolved::Shared(place, place);
    assert_eq!(
        judge.resolved_text(&name, "workspace", shared, PLAIN),
        Ok(None)
    );
    let text = judge.resolved_text(&name, "workspace", Resolved::Target(place), PLAIN);
    let text = text.unwrap().unwrap();
    assert!(text.to_str().unwrap().contains("planted()"), "{text}");
    assert!(!case.expected.contains("planted()"));
    // The record judgment makes the same comparison: a `tlc` record whose control states the
    // case's outcome draws no refusal of its violation, and one that states the text of the
    // planted function of the case's name is refused.
    let declared = top.0.join("verification/tlc");
    fs::create_dir_all(&declared).unwrap();
    let profiles = format!(r#"{{"profiles": {{"p": ["{}"]}}}}"#, case.name);
    fs::write(declared.join("expected.json"), profiles).unwrap();
    let jobs = workflow_jobs(WORKFLOW).unwrap();
    let refused = |violation: &str| -> Vec<String> {
        let violation = json::line(&Value::String(Text::from(violation)));
        let control = format!(r#"[{{"test": "{}", "violation": {violation}}}]"#, case.name);
        let tests = format!(r#"["{}"]"#, case.name);
        let cited = record("t", "tlc", &tests, &control, "r");
        let cited = cited.replace(r#""job": "tlc""#, r#""job": "tlc", "module": "p""#);
        let catalog = format!(r#"{{"baseline": "b1", "records": [{cited}]}}"#);
        let declaration = QuintDeclaration::new(&top.0);
        let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
        let refusals = judge.refusals(&json::parse(&catalog).unwrap(), &jobs);
        let violations = refusals.unwrap().into_iter();
        violations
            .filter(|refusal| refusal.code == "missing-violation")
            .map(|refusal| refusal.reason.to_string())
            .collect()
    };
    assert_eq!(refused(&case.expected), Vec::<String>::new());
    let absent = format!(
        "'planted()' is absent from the attributes and body of {}",
        case.name
    );
    assert_eq!(refused("planted()"), [absent]);
}

/// An inventory whose `miri` selection names two tests and whose crate `k` holds the workspace
/// job, with the words `HELD` and `AUX` where a case writes the holder's list and the required
/// map of the crate `aux`.
const SCOPED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {},
  "miri": {"crate": "k", "tests": ["dup::t", "gone::t"], "ignored": []},
  "ordinary": {
    "k": {"required": {"k": {"catalog": "workspace", "tests": HELD}}, "ignored": {}},
    "aux": {AUX"ignored": {}}}}"#;

/// The sources of [`SCOPED`]: both crates hold `dup::t`, each with a body of its own, and `aux`
/// alone holds `gone::t`. The manifest of `k` roots a target `unit` in the library's sources.
const SCOPED_SOURCES: [(&str, &str); 5] = [
    (
        "crates/k/Cargo.toml",
        "[package]\nname = \"k\"\n\n[[test]]\nname = \"unit\"\npath = \"src/unit.rs\"\n",
    ),
    ("crates/k/src/unit.rs", ""),
    ("crates/aux/Cargo.toml", "[package]\nname = \"aux\"\n"),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {}\n}\nmod dup {\n    #[test]\n    fn t() {\n        assert!(kernel())\n    }\n}\n",
    ),
    (
        "crates/aux/src/lib.rs",
        "mod dup {\n    #[test]\n    fn t() {\n        assert!(foreign())\n    }\n}\nmod gone {\n    #[test]\n    fn t() {\n        assert!(foreign())\n    }\n}\n",
    ),
];

/// A workspace record and a record of the `miri` lane cite the same two tests. While no other
/// crate lists them, the declaration gives both to the holder, and each record is judged in the
/// holder's crate. Once the library of `aux` lists them, they leave the holder's list and the
/// workspace record is judged in `aux`, and the lane's record is judged as before: its test with
/// no function in the holder's crate is refused, the holder's function is the text of its
/// control, and the function of `aux` is not. The same holds where a second target of the
/// holder's crate holds the lane's job and lists the two tests: the rule that gives a test to
/// the crate that lists it serves a record of the `workspace` job alone.
#[test]
fn a_record_of_another_lane_is_judged_in_the_holder_s_crate_though_another_crate_lists_its_test() {
    let of = |found: &[(Value, String, String)], id: &str| -> Vec<(String, String)> {
        let id = Value::String(Text::from(id));
        let own = found.iter().filter(|(record, ..)| *record == id);
        own.map(|(_, code, reason)| (code.clone(), reason.clone()))
            .collect()
    };
    let controls = [
        control("dup::t", "assert!(kernel())"),
        control("dup::t", "assert!(foreign())"),
        control("gone::t", "assert!(foreign())"),
    ];
    let records = [
        cites("w", &["dup::t", "gone::t"], &[]),
        record(
            "r",
            "miri",
            "[]",
            &format!("[{}]", controls.join(", ")),
            "r",
        ),
    ];
    let scoped = [
        (
            "nonexistent-test",
            "gone::t is no #[test] fn under its module path in the library of the k sources",
        ),
        (
            "missing-violation",
            "'assert!(foreign())' is absent from the attributes and body of dup::t",
        ),
        (
            "missing-violation",
            "'assert!(foreign())' is absent from the attributes and body of gone::t",
        ),
    ];
    let scoped = scoped.map(|(code, reason)| (code.to_owned(), reason.to_owned()));
    let given = SCOPED
        .replace("HELD", r#"["m::t", "dup::t", "gone::t"]"#)
        .replace("AUX", "");
    let found = judged_in(&SCOPED_SOURCES, &json::parse(&given).unwrap(), &records);
    assert_eq!(of(&found, "r"), scoped);
    let absent = "gone::t is no #[test] fn under its module path in the target k of the k sources";
    let absent = [("nonexistent-test".to_owned(), absent.to_owned())];
    assert_eq!(of(&found, "w"), absent);
    let listed = r#""required": {"aux": {"tests": ["dup::t", "gone::t"]}}, "#;
    let taken = SCOPED.replace("HELD", r#"["m::t"]"#).replace("AUX", listed);
    let found = judged_in(&SCOPED_SOURCES, &json::parse(&taken).unwrap(), &records);
    assert_eq!(of(&found, "r"), scoped);
    assert_eq!(of(&found, "w"), []);
    let holding =
        r#""tests": ["m::t"]}, "unit": {"catalog": "miri", "tests": ["dup::t", "gone::t"]}}"#;
    let held = taken.replace(r#""tests": ["m::t"]}}"#, holding);
    assert_ne!(held, taken);
    let found = judged_in(&SCOPED_SOURCES, &json::parse(&held).unwrap(), &records);
    assert_eq!(of(&found, "r"), scoped);
    assert_eq!(of(&found, "w"), []);
}

/// The sources of the cases that judge a declared inventory with two holders in the crate
/// `kernel`: its library, its integration target `unit` and the target `cases` of `tools` each
/// hold `dup::t` with a body of its own, the library of `tools` holds none, and the library of
/// `extra` holds a fourth.
const LANE_SOURCES: [(&str, &str); 7] = [
    ("crates/kernel/Cargo.toml", "[package]\nname = \"kernel\"\n"),
    (
        "crates/kernel/src/lib.rs",
        "mod dup {\n    #[test]\n    fn t() {\n        assert!(library())\n    }\n}\n",
    ),
    (
        "crates/kernel/tests/unit.rs",
        "mod dup {\n    #[test]\n    fn t() {\n        assert!(integration())\n    }\n}\n",
    ),
    ("crates/tools/Cargo.toml", "[package]\nname = \"tools\"\n"),
    ("crates/tools/src/lib.rs", ""),
    (
        "crates/tools/tests/cases.rs",
        "mod dup {\n    #[test]\n    fn t() {\n        assert!(foreign())\n    }\n}\n",
    ),
    (
        "crates/extra/src/lib.rs",
        "mod dup {\n    #[test]\n    fn t() {\n        assert!(extra())\n    }\n}\n",
    ),
];

/// The refusals of the record `id` among `found`: each one's code and reason.
fn of_record(found: &[(Value, String, String)], id: &str) -> Vec<(String, String)> {
    let id = Value::String(Text::from(id));
    let own = found.iter().filter(|(record, ..)| *record == id);
    own.map(|(_, code, reason)| (code.clone(), reason.clone()))
        .collect()
}

/// The lanes `miri` and `sweep` run the library of the crate `kernel`. Their records cite a
/// test that a `workspace` record and a record of the job `other` cite too, and the crate holds
/// the `workspace` job in its library and the job `other` in an integration target, in either
/// order. Each lane's control is judged against the library's function in every declaration:
/// while no other crate lists the test; once the target `cases` of `tools` lists it, which
/// takes it from the `workspace` holder and gives it to the integration holder where that one
/// stands behind; and where `cases` holds a job of its own and so answers for the test as the
/// last holder of the inventory. The integration target's body and the body of `cases` are no
/// text of the lane's control. The record of `other` is judged where it was while no other
/// crate listed the test, in each of those declarations: against the library's function where
/// the `workspace` holder stands ahead, and against its own target's function where its holder
/// does. A test the `workspace` holder's target ignores was never the
/// holder's: a lane's record that cites it is read from the library all the same, with and
/// without the other crate's list, so its control is judged against the library's function.
#[test]
fn a_record_of_a_lane_that_runs_one_library_is_read_from_its_crate_s_roots() {
    use crate::selector::other_crate_tests::{KERNEL, TOOLS, UNIT, inventory, loaded, unit_first};
    let controls = ["library", "integration", "foreign"]
        .map(|body| control("dup::t", &format!("assert!({body}())")))
        .join(", ");
    let lane = |id: &str, job: &str| record(id, job, "[]", &format!("[{controls}]"), "r");
    let records = [
        cites("w", &["dup::t"], &[]),
        record("o", "other", "[]", &format!("[{controls}]"), "r"),
        lane("r", "miri"),
        lane("s", "sweep"),
    ];
    let absent = |body: &str| {
        let reason =
            format!("'assert!({body}())' is absent from the attributes and body of dup::t");
        ("missing-violation".to_owned(), reason)
    };
    let judged = |job: &str, bodies: &[&str]| {
        // The lanes are jobs of the workflow, each on its runner; `other` is no job of it.
        let unknown = format!("job '{job}' is not a workflow job");
        let mut expected = vec![("missing-job".to_owned(), unknown)];
        expected.retain(|_| job == "other");
        expected.extend(bodies.iter().map(|body| absent(body)));
        expected
    };
    let selected = |inventory: String| {
        let miri = inventory.replace(r#"["k::one"]"#, r#"["k::one", "dup::t"]"#);
        let sweep = miri.replace(r#"["k::sweep"]"#, r#"["k::sweep", "dup::t"]"#);
        assert_ne!(sweep, miri);
        assert_ne!(miri, inventory);
        sweep
    };
    let unit = UNIT.replace(r#"["u::listed"]"#, r#"["u::listed"], "catalog": "other""#);
    let listing = TOOLS.replace(r#"["words::holds"]"#, r#"["words::holds", "dup::t"]"#);
    let holding = listing.replace(r#""dup::t"]"#, r#""dup::t"], "catalog": "third""#);
    assert_ne!(holding, listing);
    for tools in [TOOLS, &listing, &holding] {
        let orders = [
            (inventory(KERNEL, &unit, tools), ["integration", "foreign"]),
            (unit_first(KERNEL, &unit, tools), ["library", "foreign"]),
        ];
        for (planted, other) in orders {
            let declared = loaded(&selected(planted), &[], &records).expect(tools);
            let found = judged_in(&LANE_SOURCES, &declared, &records);
            for (id, job) in [("r", "miri"), ("s", "sweep")] {
                let expected = judged(job, &["integration", "foreign"]);
                assert_eq!(of_record(&found, id), expected, "{tools}");
            }
            assert_eq!(of_record(&found, "o"), judged("other", &other), "{tools}");
            assert_eq!(of_record(&found, "w"), [], "{tools}");
        }
    }
    let records = [records[0].clone(), records[2].clone()];
    for tools in [TOOLS, &listing] {
        let planted = selected(inventory(KERNEL, UNIT, tools));
        let declared = loaded(&planted, &[("kernel", "dup::t")], &records).expect(tools);
        let found = judged_in(&LANE_SOURCES, &declared, &records);
        let expected = judged("miri", &["integration", "foreign"]);
        assert_eq!(of_record(&found, "r"), expected, "{tools}");
    }
}

const LIBRARY: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {},
  "miri": {"crate": "k", "tests": ["m::t", "deep::nested", "only::binary"], "ignored": []},
  "ordinary": {"k": {"required": {"k": {"catalog": "workspace",
    "tests": ["m::t", "deep::nested", "only::binary"]}}, "ignored": {}}}}"#;

const LIBRARY_SOURCES: [(&str, &str); 3] = [
    (
        "crates/k/Cargo.toml",
        "[package]\nname = \"k\"\n\n[[bin]]\nname = \"k\"\ntest = false\n",
    ),
    (
        "crates/k/src/lib.rs",
        concat!(
            "mod m {\n    #[test]\n    fn t() {\n        assert!(library())\n    }\n}\n",
            "mod deep {\n    fn wrapper() {\n        #[test]\n        fn nested() {\n",
            "            assert!(below())\n        }\n    }\n}\n",
        ),
    ),
    (
        "crates/k/src/main.rs",
        "mod only {\n    #[test]\n    fn binary() {\n        assert!(main_root())\n    }\n}\n",
    ),
];

/// A record of a lane that runs one crate's library reads one origin for its test function and
/// for its control's text: the library file of the crate the inventory's `miri` entry names. A
/// test of the library is admitted with its control. A test that stands only in the crate's
/// binary root, or below a function's body, is no test the lane's run of the library lists,
/// and is refused though the holder lists it. Where the inventory names no crate for the lane,
/// the lane has no library to read and its citation is refused.
#[test]
fn a_record_of_a_lane_that_runs_one_library_is_asked_of_that_library_s_file_alone() {
    let inventory = json::parse(LIBRARY).unwrap();
    let lane = |tests: &str, controls: &[String]| {
        let controls = format!("[{}]", controls.join(", "));
        [record("r", "miri", tests, &controls, "r")]
    };
    let judged = |inventory: &Value, records: &[String]| {
        of_record(&judged_in(&LIBRARY_SOURCES, inventory, records), "r")
    };
    let held = lane(r#"["m::t"]"#, &[control("m::t", "assert!(library())")]);
    assert_eq!(judged(&inventory, &held), []);
    let outside = lane(r#"["deep::nested", "only::binary"]"#, &[]);
    let untested = |test: &str| {
        let place = "is no #[test] fn under its module path in the library of the k sources";
        ("nonexistent-test".to_owned(), format!("{test} {place}"))
    };
    let expected = [untested("deep::nested"), untested("only::binary")];
    assert_eq!(judged(&inventory, &outside), expected);
    let unnamed = json::parse(&LIBRARY.replace(r#""crate": "k", "#, "")).unwrap();
    let reason = "m::t is cited by a lane that runs one crate's library, and the inventory's \
                  miri entry names no crate";
    let refused = ("nonexistent-test".to_owned(), reason.to_owned());
    let found = judged(&unnamed, &held);
    assert_eq!(found[..1], [refused]);
    // The binary root's function is no text of the lane's control either: a control on the
    // name that the binary root alone holds is refused for its name and for its violation,
    // which that function holds.
    let binary = control("only::binary", "assert!(main_root())");
    let text = "'assert!(main_root())' is absent from the attributes and body of only::binary";
    let expected = [
        untested("only::binary"),
        ("missing-violation".to_owned(), text.to_owned()),
    ];
    assert_eq!(judged(&inventory, &lane("[]", &[binary])), expected);
}

/// A record whose job's own holder does not list its test is judged by the last holder of that
/// holder's crate that does, and not by a later holder of another crate. The crate `kernel`
/// holds the `workspace` job in its library and the job `other` in its integration target, and
/// the target `cases` of `tools` holds a third job; a record of each job cites one test, which
/// the declaration gives to the library and to `cases`. The record of `other` is judged against
/// the library's function, and the body of `cases` is no text of its control.
#[test]
fn a_record_whose_own_holder_lacks_its_test_is_judged_by_a_holder_of_that_crate() {
    use crate::selector::other_crate_tests::{
        KERNEL, TOOLS, UNIT, inventory, loaded, tests as listed,
    };
    let controls = ["library", "foreign"]
        .map(|body| control("dup::t", &format!("assert!({body}())")))
        .join(", ");
    let records = [
        cites("w", &["dup::t"], &[]),
        record("o", "other", "[]", &format!("[{controls}]"), "r"),
        record("t", "third", r#"["dup::t"]"#, "[]", "r"),
    ];
    let unit = UNIT.replace(r#"["u::listed"]"#, r#"["u::listed"], "catalog": "other""#);
    let holding = TOOLS.replace(
        r#""tests": ["words::holds"]"#,
        r#""tests": ["words::holds"], "catalog": "third""#,
    );
    let declared = loaded(&inventory(KERNEL, &unit, &holding), &[], &records).unwrap();
    assert_eq!(
        listed(&declared, "kernel", "kernel"),
        ["k::control", "dup::t"]
    );
    assert_eq!(listed(&declared, "kernel", "unit"), ["u::listed"]);
    assert_eq!(
        listed(&declared, "tools", "cases"),
        ["words::holds", "dup::t"]
    );
    let found = judged_in(&LANE_SOURCES, &declared, &records);
    let expected = [
        ("missing-job", "job 'other' is not a workflow job"),
        (
            "missing-violation",
            "'assert!(foreign())' is absent from the attributes and body of dup::t",
        ),
    ];
    let expected = expected.map(|(code, reason)| (code.to_owned(), reason.to_owned()));
    assert_eq!(of_record(&found, "o"), expected);
}

/// The declaration takes no test from a record the shape rule fails, so such a record of a
/// second holder's job that cites a committed test of that holder leaves the test committed:
/// the workspace record that cites the same test is refused as it is without that record, for
/// the two committed lists that hold the test.
#[test]
fn a_record_the_shape_rule_fails_moves_no_citation_of_another_record() {
    let shared = "twice::t is listed by the required targets service of crate aux and unit of \
                  crate k, and a cited test belongs to one target";
    let shared = ("nonexistent-test".to_owned(), shared.to_owned());
    let valid = cites("a", &[], &[control("twice::t", "x")]);
    assert_eq!(
        placed(std::slice::from_ref(&valid)),
        std::slice::from_ref(&shared)
    );
    let lacking = r#"{"id": "lacking", "job": "other", "tests": ["twice::t"]}"#;
    let found = placed(&[valid, lacking.to_owned()]);
    let fields = "needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', \
                  'controls', 'reference']";
    assert_eq!(
        found,
        [shared, ("malformed-record".to_owned(), fields.to_owned())]
    );
}

/// Where the other crate requires nothing, the declaration gives each cited test to the holder,
/// and the admission asks the holder's sources for it: the holder's own test is admitted, and a
/// test that only the other crate's target declares is refused as no test function of the
/// holder's crate, with no search of the crate that declares it.
#[test]
fn a_test_of_a_crate_that_requires_nothing_is_the_holder_s_and_is_asked_of_its_sources() {
    use crate::selector::other_crate_tests::{
        KERNEL, UNIT, inventory, loaded, record as cited, tests as listed,
    };
    let bare = r#""tools": {"targets": ["tools_lib", "cases"]}"#;
    let records = [
        cited("local", &["k::cited"], &[]),
        cited("foreign", &["words::holds"], &[]),
    ];
    let declared = loaded(&inventory(KERNEL, UNIT, bare), &[], &records).unwrap();
    assert_eq!(
        listed(&declared, "kernel", "kernel"),
        ["k::control", "k::cited", "words::holds"]
    );
    let ids = ["local", "foreign"].map(|id| Value::String(Text::from(id)));
    let found: Vec<(String, String, String)> = judged_in(&DECLARED_SOURCES, &declared, &records)
        .into_iter()
        .filter(|(record, ..)| ids.contains(record))
        .map(|(record, code, reason)| (json::line(&record), code, reason))
        .collect();
    let absent = "words::holds is no #[test] fn under its module path in the target kernel of the kernel sources";
    let expected = [(
        "\"foreign\"".to_owned(),
        "nonexistent-test".to_owned(),
        absent.to_owned(),
    )];
    assert_eq!(found, expected);
}

/// A source read for a test that another crate's list places holds a carriage return with no
/// line feed behind it, inside a line comment ahead of `#[test]`: the judgment ends with a fault
/// that names the file and the line, and admits nothing from it. The same source with each line
/// ended by a carriage return and a line feed is admitted.
#[test]
fn a_placed_test_s_source_with_a_lone_carriage_return_ends_the_judgment() {
    let inventory = json::parse(ROOTED).unwrap();
    let returned = |file: &'static str, text: &'static str| -> Vec<(&str, &str)> {
        let kept = ROOTED_SOURCES.iter().filter(|(name, _)| *name != file);
        kept.copied().chain([(file, text)]).collect()
    };
    let hidden =
        "mod p {\n    // note\r    #[test]\n    fn t() {\n        assert!(probe())\n    }\n}\n";
    let sources = returned("crates/bare/tests/probe.rs", hidden);
    let records = [cites(
        "a",
        &["p::t"],
        &[control("p::t", "assert!(probe())")],
    )];
    let fault = judging(&sources, &inventory, &records).unwrap_err();
    let words = fault.to_string();
    assert!(words.contains("crates/bare/tests/probe.rs"), "{words}");
    assert!(
        words.contains("line 2: a carriage return with no line feed behind it"),
        "{words}"
    );
    let ended =
        "mod p {\r\n    #[test]\r\n    fn t() {\r\n        assert!(probe())\r\n    }\r\n}\r\n";
    let sources = returned("crates/bare/tests/probe.rs", ended);
    let found = judging(&sources, &inventory, &records).unwrap();
    let found: Vec<&(Value, String, String)> = found
        .iter()
        .filter(|(record, ..)| *record == Value::String(Text::from("a")))
        .collect();
    assert!(found.is_empty(), "{found:?}");
}

const SHAPES: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
  "far": {"required": {"shapes": {"tests": ["r", "r#type", "sized", "never", "refuses"]}},
          "ignored": {}}}}"#;

const SHAPES_SOURCES: [(&str, &str); 4] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n}\n",
    ),
    ("crates/far/Cargo.toml", "[package]\nname = \"far\"\n"),
    (
        "crates/far/tests/shapes.rs",
        concat!(
            "#[test]\nfn r#type() {\n    assert!(raw())\n}\n\n",
            "#[test]\nfn sized() -> Result<(), [u8; { 2 }]> {\n    assert!(body())\n}\n\n",
            "#[cfg(any())]\n#[test]\nfn never() {\n    assert!(disabled())\n}\n\n",
            "#[test]\n#[should_panic(\n    expected = \"the index lacks a file\"\n)] // reason\n",
            "fn refuses() {\n    panic!()\n}\n",
        ),
    ),
];

/// Test lookup matches the full identifier and requires an enabled `#[test]` function.
#[test]
fn a_test_another_crate_lists_is_read_by_its_listed_name_from_the_function_a_build_holds() {
    let inventory = json::parse(SHAPES).unwrap();
    let judged = |records: &[String]| -> Vec<(String, String)> {
        judged_in(&SHAPES_SOURCES, &inventory, records)
            .into_iter()
            .filter(|(record, ..)| *record != Value::String(Text::from("qemu")))
            .map(|(_, code, reason)| (code, reason))
            .collect()
    };
    let controls = [
        control("r#type", "assert!(raw())"),
        control("sized", "assert!(body())"),
        control("refuses", "the index lacks a file"),
    ];
    let tests = ["m::t", "r#type", "sized", "refuses"];
    let admitted = judged(&[cites("a", &tests, &controls)]);
    assert_eq!(admitted, Vec::<(String, String)>::new());
    let controls = [
        control("r", "assert!(raw())"),
        control("never", "assert!(disabled())"),
        control("sized", "assert!(raw())"),
    ];
    let found = judged(&[cites("a", &["r", "never"], &controls)]);
    let untested = [
        "r is no #[test] fn under its module path in the target shapes of the far sources",
        "never is no #[test] fn under its module path in the target shapes of the far sources",
    ];
    let absent = [
        "'assert!(raw())' is absent from the attributes and body of r",
        "'assert!(disabled())' is absent from the attributes and body of never",
        "'assert!(raw())' is absent from the attributes and body of sized",
    ];
    let cited = untested.iter().chain(&untested);
    let expected: Vec<(String, String)> = cited
        .map(|reason| ("nonexistent-test", reason))
        .chain(absent.iter().map(|reason| ("missing-violation", reason)))
        .map(|(code, reason)| (code.to_owned(), (*reason).to_owned()))
        .collect();
    assert_eq!(found, expected);
}

const GATES: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
  "far": {"required": {"gates": {"tests": ["crossed::t", "spelled", "linux::t", "either::t",
                                            "armed", "tooled::t"]}},
          "ignored": {}}}}"#;

const GATES_SOURCES: [(&str, &str); 4] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n}\n",
    ),
    ("crates/far/Cargo.toml", "[package]\nname = \"far\"\n"),
    (
        "crates/far/tests/gates.rs",
        concat!(
            "#[cfg(target_arch = \"x86_64\")]\nmod crossed {\n",
            "    #[cfg(target_arch = \"aarch64\")]\n    #[test]\n    fn t() {\n",
            "        assert!(crossed())\n    }\n}\n\n",
            "#[cfg(not(all()))]\n#[test]\nfn spelled() {\n    assert!(spelled())\n}\n\n",
            "#[cfg(all(test, target_os = \"linux\", target_pointer_width = \"64\",))]\n",
            "mod linux {\n    #[test]\n    fn t() {\n        assert!(linux())\n    }\n}\n\n",
            "#[cfg(any(miri, not(loom), kani))]\nmod either {\n",
            "    #[test]\n    fn t() {\n        assert!(either())\n    }\n}\n\n",
            "#[cfg(target_arch = \"aarch64\")]\n#[test]\nfn armed() {\n    assert!(armed())\n}\n\n",
            "#[cfg(kani)]\nmod tooled {\n    #[test]\n    fn t() {}\n}\n",
        ),
    ),
];

/// A test another crate's list places is credited where one build of the lane compiles it with
/// every module on its way. A module only one architecture builds around a function only the
/// other builds stands in no build, and neither does a function under a predicate that is false
/// by another spelling than `any()`: both are refused. A module under the lane's own options, a
/// predicate that an option the tables hold decides beside one they do not, and a function one
/// architecture builds are admitted. A module under `cfg(kani)`, which no build of the
/// workspace lane sets, stands in none of them, and its test is refused.
#[test]
fn a_placed_test_is_credited_where_one_build_holds_its_whole_way() {
    let inventory = json::parse(GATES).unwrap();
    let judged = |records: &[String]| -> Vec<(String, String)> {
        judged_in(&GATES_SOURCES, &inventory, records)
            .into_iter()
            .filter(|(record, ..)| *record != Value::String(Text::from("qemu")))
            .map(|(_, code, reason)| (code, reason))
            .collect()
    };
    let controls = [
        control("linux::t", "assert!(linux())"),
        control("either::t", "assert!(either())"),
        control("armed", "assert!(armed())"),
    ];
    let tests = ["m::t", "linux::t", "either::t", "armed"];
    let admitted = judged(&[cites("a", &tests, &controls)]);
    assert_eq!(admitted, Vec::<(String, String)>::new());
    let controls = [control("spelled", "assert!(spelled())")];
    let found = judged(&[cites("a", &["crossed::t", "spelled"], &controls)]);
    let untested = |test: &str| {
        let place = "is no #[test] fn under its module path in the target gates of the far sources";
        ("nonexistent-test".to_owned(), format!("{test} {place}"))
    };
    let absent = "'assert!(spelled())' is absent from the attributes and body of spelled";
    let expected = [
        untested("crossed::t"),
        untested("spelled"),
        untested("spelled"),
        ("missing-violation".to_owned(), absent.to_owned()),
    ];
    assert_eq!(found, expected);
    let records = [cites("a", &["tooled::t"], &[])];
    assert_eq!(judged(&records), [untested("tooled::t")]);
}

/// The inventory of [`HOSTED_SOURCES`]: the integration target `history` of the crate `far`.
const HOSTED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
  "far": {"required": {"history": {"tests": ["checks::held", "plain", "flagged",
                                              "featured::t"]}},
          "ignored": {}}}}"#;

/// An integration target that opens with `cfg(unix)`, as the kernel's store-history target
/// does, with a test behind the target's environment and endianness, a plain test, a test
/// behind flags no build of the workspace lane sets, and a module behind a feature.
const HOSTED_SOURCES: [(&str, &str); 4] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n}\n",
    ),
    ("crates/far/Cargo.toml", "[package]\nname = \"far\"\n"),
    (
        "crates/far/tests/history.rs",
        concat!(
            "#![cfg(unix)]\n\nmod checks {\n",
            "    #[cfg(all(target_env = \"gnu\", target_endian = \"little\"))]\n",
            "    #[test]\n    fn held() {\n        assert!(history())\n    }\n}\n\n",
            "#[test]\nfn plain() {\n    assert!(plain())\n}\n\n",
            "#[cfg(not(any(kani, windows, target_family = \"wasm\")))]\n",
            "#[test]\nfn flagged() {\n    assert!(flagged())\n}\n\n",
            "#[cfg(feature = \"wide\")]\nmod featured {\n    #[test]\n    fn t() {}\n}\n",
        ),
    ),
];

/// A build's known options are derived from its target, its package and its mode. The
/// workspace lane's build is of the Unix family, of the GNU environment and little-endian,
/// and sets neither `kani` nor `windows`: a test of a target that opens with `cfg(unix)`, a
/// test behind the environment and the endianness, the plain test beside them and a test
/// behind the negation of flags the build leaves unset are admitted with their controls. An
/// option the tables hold no value for stays undecided: a module behind a feature is a fault
/// that names the file and the attribute, and admits nothing.
#[test]
fn a_test_behind_an_option_the_build_s_target_and_mode_decide_is_weighed() {
    let inventory = json::parse(HOSTED).unwrap();
    let controls = [
        control("checks::held", "assert!(history())"),
        control("plain", "assert!(plain())"),
        control("flagged", "assert!(flagged())"),
    ];
    let tests = ["m::t", "checks::held", "plain", "flagged"];
    let records = [cites("a", &tests, &controls)];
    let found = judged_in(&HOSTED_SOURCES, &inventory, &records);
    assert_eq!(of_record(&found, "a"), []);
    let records = [cites("a", &["featured::t"], &[])];
    let fault = judging(&HOSTED_SOURCES, &inventory, &records).unwrap_err();
    let words = fault.to_string();
    assert!(words.contains("crates/far/tests/history.rs"), "{words}");
    assert!(
        words.contains("a condition the reader cannot weigh: #[cfg(feature = \"wide\")]"),
        "{words}"
    );
}

/// The inventory of [`TEXTS_SOURCES`]: the integration target `texts` of the crate `far`.
const TEXTS: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
  "far": {"required": {"texts": {"tests": ["split", "lone", "edged::t"]}},
          "ignored": {}}}}"#;

/// A name that is a test in the build for one architecture and a plain function in the build
/// for the other, a test both builds hold, and a test below a module whose gate one
/// architecture decides and the other leaves undecided.
const TEXTS_SOURCES: [(&str, &str); 4] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n}\n",
    ),
    ("crates/far/Cargo.toml", "[package]\nname = \"far\"\n"),
    (
        "crates/far/tests/texts.rs",
        concat!(
            "#[cfg(target_arch = \"x86_64\")]\n#[test]\nfn split() {\n    assert!(tested())\n}\n\n",
            "#[cfg(target_arch = \"aarch64\")]\nfn split() {\n    helper()\n}\n\n",
            "#[test]\nfn lone() {\n    assert!(lone())\n}\n\n",
            "#[cfg(any(target_arch = \"x86_64\", feature = \"wide\"))]\nmod edged {\n",
            "    #[test]\n    fn t() {\n        assert!(edged())\n    }\n}\n",
        ),
    ),
];

/// A control of a lane that runs libtest is judged against the text of the test, in the
/// builds that hold it as a test. A plain function of the test's name that the other
/// architecture's build holds in its place is no text of the test: the control is judged
/// against the test's text and is admitted, and a violation that the plain function alone
/// holds is refused. A test both builds hold has its one text. A text that one build gives
/// beside a build whose way to the test holds an undecided gate stands for nothing: the
/// other build's fault ends the judgment, with the file and the attribute, though the
/// citation itself is credited on the build that holds the test whole.
#[test]
fn a_control_is_judged_against_the_test_s_text_in_the_builds_that_hold_the_test() {
    let inventory = json::parse(TEXTS).unwrap();
    let judged = |records: &[String]| {
        let found = judged_in(&TEXTS_SOURCES, &inventory, records);
        of_record(&found, "a")
    };
    let controls = [
        control("split", "assert!(tested())"),
        control("lone", "assert!(lone())"),
    ];
    let records = [cites("a", &["m::t", "split", "lone"], &controls)];
    assert_eq!(judged(&records), []);
    let records = [cites("a", &[], &[control("split", "helper()")])];
    let absent = "'helper()' is absent from the attributes and body of split";
    let expected = [("missing-violation".to_owned(), absent.to_owned())];
    assert_eq!(judged(&records), expected);
    let records = [cites("a", &["edged::t"], &[])];
    assert_eq!(judged(&records), []);
    let records = [cites("a", &[], &[control("edged::t", "assert!(edged())")])];
    let fault = judging(&TEXTS_SOURCES, &inventory, &records).unwrap_err();
    let words = fault.to_string();
    assert!(words.contains("crates/far/tests/texts.rs"), "{words}");
    assert!(words.contains("feature = \"wide\""), "{words}");
}

/// The inventory of [`LIVE_SOURCES`]: the integration target `live` of the crate `far`.
const LIVE: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
  "far": {"required": {"live": {"tests": ["commented", "documented", "dead", "spoken",
                                           "marked", "opened", "noted", "parted"]}},
          "ignored": {}}}}"#;

/// Tests of the target `live`. Four hold the violation's words in a comment of the body, in
/// the documentation above the header, in a statement under a `cfg`, and in the message of
/// an assertion the build compiles. Two hold them in a statement under a `cfg` whose
/// attribute is written with a mark the lexer reads as white space, and two in a body below
/// a header whose own run holds a `cfg` behind a comment's line or a blank line.
const LIVE_SOURCES: [(&str, &str); 4] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n}\n",
    ),
    ("crates/far/Cargo.toml", "[package]\nname = \"far\"\n"),
    (
        "crates/far/tests/live.rs",
        concat!(
            "#[test]\nfn commented() {\n    // assert!(violated())\n    holds();\n}\n\n",
            "/// The control: assert!(violated())\n#[test]\nfn documented() {\n",
            "    /* assert!(violated()) */\n    holds();\n}\n\n",
            "#[test]\nfn dead() {\n    #[cfg(any())]\n    assert!(violated());\n",
            "    holds();\n}\n\n",
            "#[test]\nfn spoken() {\n    assert!(holds(), \"the invariant is violated\");\n}\n\n",
            "#[test]\nfn marked() {\n    #\u{200e}[cfg(any())]\n    assert!(violated());\n",
            "    holds();\n}\n\n",
            "#[test]\nfn opened() {\n    {\n        #!\u{200f}[cfg(any())]\n",
            "        assert!(violated());\n    }\n    holds();\n}\n\n",
            "#[test]\n// a note\n#[cfg(test)]\nfn noted() {\n    assert!(violated());\n}\n\n",
            "#[test]\n\n#[cfg(test)]\nfn parted() {\n    assert!(violated());\n}\n",
        ),
    ),
];

/// A control's violation is matched in the text of its test as the build reads it. Words
/// that stand only in a comment of the body or in the documentation above the header are no
/// text of the function, and a function whose body holds a statement under a `cfg` gives no
/// text, since the statement may stand in no build of the lane: each such control is
/// refused, though the test itself is credited. The message of an assertion the build
/// compiles is the function's text, and its control is admitted.
#[test]
fn a_control_s_violation_is_matched_in_the_code_the_build_compiles_and_in_no_comment() {
    let inventory = json::parse(LIVE).unwrap();
    let judged = |test: &str, violation: &str| {
        let records = [cites("a", &[test], &[control(test, violation)])];
        of_record(&judged_in(&LIVE_SOURCES, &inventory, &records), "a")
    };
    let absent = |test: &str, violation: &str| {
        let reason = format!("'{violation}' is absent from the attributes and body of {test}");
        [("missing-violation".to_owned(), reason)]
    };
    for test in ["commented", "documented"] {
        let found = judged(test, "assert!(violated())");
        assert_eq!(found, absent(test, "assert!(violated())"), "{test}");
        assert_eq!(judged(test, "holds();"), [], "{test}");
    }
    for violation in ["assert!(violated())", "holds();"] {
        assert_eq!(judged("dead", violation), absent("dead", violation));
    }
    assert_eq!(judged("spoken", "the invariant is violated"), []);
}

/// U+200E and U+200F are white space to the Rust lexer. A statement under a `cfg` whose
/// attribute holds one behind its `#`, or between the `!` of an inner attribute and its
/// bracket, may stand in no build of the lane as one written with a space there: the
/// function gives no text, and a control on it is refused whatever its violation.
#[test]
fn a_cfg_in_a_body_written_with_a_lexer_s_mark_between_its_tokens_gives_no_text() {
    let inventory = json::parse(LIVE).unwrap();
    for test in ["marked", "opened"] {
        for violation in ["assert!(violated())", "holds();"] {
            let records = [cites("a", &[test], &[control(test, violation)])];
            let found = of_record(&judged_in(&LIVE_SOURCES, &inventory, &records), "a");
            let reason = format!("'{violation}' is absent from the attributes and body of {test}");
            assert_eq!(found, [("missing-violation".to_owned(), reason)], "{test}");
        }
    }
}

/// The run of attributes that a function's header owns is no part of its body. A `cfg` of
/// that run that stands behind a comment's line or behind a blank line is the header's
/// still: the function gives its text, and a control whose violation the body holds is
/// admitted. A read that starts the function's own text above that line takes the `cfg`
/// for one of the body and gives no text.
#[test]
fn a_cfg_of_the_header_s_own_run_is_no_cfg_of_the_body_behind_a_comment_or_a_blank_line() {
    let inventory = json::parse(LIVE).unwrap();
    for test in ["noted", "parted"] {
        let records = [cites("a", &[test], &[control(test, "assert!(violated())")])];
        let found = of_record(&judged_in(&LIVE_SOURCES, &inventory, &records), "a");
        assert_eq!(found, [], "{test}");
    }
}

const KERNEL: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {
      "k": {"catalog": "workspace", "tests": ["m::t"]},
      "net_unit": {"tests": ["net::holds", "net::absent"]},
      "failover_unit": {"tests": ["failover::holds", "failover::absent"]},
      "storage_unit": {"tests": ["storage::holds", "storage::absent"]},
      "soak_cli": {"tests": ["soaks", "absent"]},
      "sim_worker": {"tests": ["bundle::two_processes_agree", "bundle::by_a_constant",
                               "bundle::absent", "bundle::in_a_comment"]}},
    "ignored": {}}}}"#;

/// The sources of [`KERNEL`]: a crate whose library, three unit targets and custom worker share
/// one module tree through a sibling include, as the kernel crate's do, beside an integration
/// target in a flat file of its own. Each unit target's list holds one test of the tree and one
/// name that is no test there: a plain function, no function, and no function of a module file.
const KERNEL_SOURCES: [(&str, &str); 9] = [
    (
        "crates/k/Cargo.toml",
        concat!(
            "[package]\nname = \"k\"\nedition = \"2024\"\n\n",
            "[[test]]\nname = \"sim_worker\"\npath = \"src/worker.rs\"\nharness = false\n\n",
            "[[test]]\nname = \"net_unit\"\npath = \"src/net_unit.rs\"\n\n",
            "[[test]]\nname = \"failover_unit\"\npath = \"src/failover_unit.rs\"\n\n",
            "[[test]]\nname = \"storage_unit\"\npath = \"src/storage_unit.rs\"\n",
        ),
    ),
    ("crates/k/src/lib.rs", "::core::include!(\"mod.rs\");\n"),
    (
        "crates/k/src/net_unit.rs",
        "::core::include!(\"mod.rs\");\n",
    ),
    (
        "crates/k/src/failover_unit.rs",
        "::core::include!(\"mod.rs\");\n",
    ),
    (
        "crates/k/src/storage_unit.rs",
        "::core::include!(\"mod.rs\");\n",
    ),
    (
        "crates/k/src/worker.rs",
        concat!(
            "::core::include!(\"mod.rs\");\n",
            "// (\"bundle::in_a_comment\", agree),\n",
            "const NAMED: &str = \"bundle::by_a_constant\";\n",
            "const CASES: [(&str, fn()); 2] = [\n",
            "    (\"bundle::two_processes_agree\", agree),\n    (NAMED, agree),\n];\n",
            "fn agree() {\n    let _ = \"bundle::absent\";\n}\nfn run() {}\nfn main() {\n    run(&CASES);\n}\n",
        ),
    ),
    (
        "crates/k/src/mod.rs",
        concat!(
            "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n}\n",
            "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]\n",
            "mod net {\n    #[test]\n    fn holds() {\n        assert!(net())\n    }\n\n",
            "    fn absent() {}\n}\n",
            "mod failover {\n    #[test]\n    fn holds() {\n        assert!(failover())\n    }\n}\n",
            "#[cfg(test)]\nmod storage;\n",
        ),
    ),
    (
        "crates/k/src/storage.rs",
        "#[test]\nfn holds() {\n    assert!(storage())\n}\n",
    ),
    (
        "crates/k/tests/soak_cli.rs",
        "#[test]\nfn soaks() {\n    assert!(soak())\n}\n",
    ),
];

/// The refusals of one workspace record under [`KERNEL`] that cites `tests` with `controls`.
fn kernel(tests: &[&str], controls: &[String]) -> Vec<(String, String)> {
    let inventory = json::parse(KERNEL).unwrap();
    let records = [cites("a", tests, controls)];
    let found = judged_in(&KERNEL_SOURCES, &inventory, &records);
    of_record(&found, "a")
}

/// A cited test of a required target of the holder's own crate that is no holder is asked of
/// that target's own source: `held` is a test there and is admitted with a control whose
/// violation its function holds, and `absent`, which the target's list holds and its source
/// does not declare as a test, is refused with the target and the crate.
fn a_second_target_answers(target: &str, held: &str, body: &str, absent: &str) {
    let control = control(held, &format!("assert!({body}())"));
    assert_eq!(kernel(&["m::t", held], &[control]), [], "{target}");
    let place = "is no #[test] fn under its module path in the target";
    let reason = format!("{absent} {place} {target} of the k sources");
    let refused = [("nonexistent-test".to_owned(), reason)];
    assert_eq!(kernel(&[absent], &[]), refused, "{target}");
}

#[test]
fn a_cited_test_of_a_unit_target_at_its_own_file_of_src_is_asked_of_that_file_s_tree() {
    a_second_target_answers("net_unit", "net::holds", "net", "net::absent");
}

#[test]
fn a_cited_test_of_a_second_unit_target_with_no_such_function_is_refused() {
    a_second_target_answers(
        "failover_unit",
        "failover::holds",
        "failover",
        "failover::absent",
    );
}

#[test]
fn a_cited_test_of_a_third_unit_target_is_followed_into_its_module_file() {
    a_second_target_answers(
        "storage_unit",
        "storage::holds",
        "storage",
        "storage::absent",
    );
}

#[test]
fn a_cited_test_of_an_integration_target_of_the_holder_s_crate_is_asked_of_its_flat_file() {
    a_second_target_answers("soak_cli", "soaks", "soak", "absent");
}

/// A target that runs its own harness lists the cases of the table in its root, and a cited
/// id of it is a case string and no path of a function. The admission asks the table for the
/// case itself: an entry by its literal and an entry by a string constant are admitted, and a
/// name that the target's list holds and its table does not is refused, also where the same
/// spelling stands in a comment or in a function of the root.
#[test]
fn a_cited_case_of_a_custom_harness_target_is_asked_of_its_table_of_cases() {
    let held = ["bundle::two_processes_agree", "bundle::by_a_constant"];
    assert_eq!(kernel(&held, &[]), []);
    let listed = "is listed for the target sim_worker of crate k";
    let absent = "the table of cases in its root holds no such case";
    for case in ["bundle::absent", "bundle::in_a_comment"] {
        let reason = format!("{case} {listed}, and {absent}");
        let refused = [("nonexistent-test".to_owned(), reason)];
        assert_eq!(kernel(&[case], &[]), refused, "{case}");
    }
}

#[test]
fn the_cases_that_each_build_of_a_lane_gives_alike_are_held_once_for_their_root() {
    let top = Scratch::new("catalog-held-cases");
    for (name, text) in KERNEL_SOURCES {
        let path = top.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let inventory = json::parse(KERNEL).unwrap();
    let quint = listing(&top, "[]");
    let declaration = QuintDeclaration::new(&top.0);
    let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
    let (krate, target) = (Text::from("k"), Text::from("sim_worker"));
    let place = Place {
        krate: &krate,
        target: &target,
    };
    let held = ["bundle::two_processes_agree", "bundle::by_a_constant"];
    for case in held {
        let found = judge.unresolved(&Text::from(case), Resolved::Target(place), PLAIN);
        assert_eq!(found, Ok(None), "{case}");
    }
    let names: usize = held.iter().map(|case| case.len()).sum();
    assert_eq!(judge.held_case_bytes(), names);
}

/// The inventory of the cases on a holder at its crate's library: the holder `k` of the
/// `workspace` job lists a test of its library, a test that the crate's binary root alone
/// holds and a test of a module that two files stand for.
const HOLDER: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace",
                           "tests": ["m::t", "only::binary", "twice::t"]}},
        "ignored": {}}}}"#;

/// The manifest of the holder's crate in [`HOLDER`]'s cases: a library beside a binary of the
/// package's name whose tests are off, so the library is the one target of the name.
const HOLDER_MANIFEST: &str =
    "[package]\nname = \"k\"\n\n[[bin]]\nname = \"k\"\npath = \"src/main.rs\"\ntest = false\n";

/// The sources of [`HOLDER`] beside the manifest: the library holds `m::t`, and the binary
/// root alone holds `only::binary`, which no test build compiles.
const HOLDER_SOURCES: [(&str, &str); 2] = [
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(library())\n    }\n}\n",
    ),
    (
        "crates/k/src/main.rs",
        "mod only {\n    #[test]\n    fn binary() {\n        assert!(binary())\n    }\n}\nfn main() {}\n",
    ),
];

/// The judgment of one workspace record that cites `tests` with `controls` under [`HOLDER`],
/// in a checkout of `manifest`, [`HOLDER_SOURCES`] and `further`.
fn held_by_the_library(
    manifest: &str,
    further: &[(&str, &str)],
    tests: &[&str],
    controls: &[String],
) -> Result<Vec<(String, String)>, Fault> {
    let mut sources = vec![("crates/k/Cargo.toml", manifest)];
    sources.extend(HOLDER_SOURCES);
    sources.extend(further.iter().copied());
    let inventory = json::parse(HOLDER).unwrap();
    let found = judging(&sources, &inventory, &[cites("a", tests, controls)])?;
    Ok(of_record(&found, "a"))
}

/// A holder at its crate's library is read from the library file that the crate's manifest
/// selects, and from no other root of the crate: the name query and the text query read that
/// one root for the lane's build. A test of the library is admitted with its control. A test
/// that the binary root alone holds is refused with its target and crate, and so is a control
/// on it: a binary whose tests are off stands in no test build, so a read of both roots of
/// the package would credit a test that nothing runs. A manifest that roots the library at
/// another file refuses the citation with that file, since `src/lib.rs` is then no root of
/// the library. A module of the library that a flat file and a `mod.rs` both stand for ends
/// the judgment with the flat file's path: the build refuses such a module, so neither file
/// proves a test.
#[test]
fn a_holder_at_its_crate_s_library_is_read_from_the_library_its_manifest_selects_alone() {
    let own = control("m::t", "assert!(library())");
    let admitted = held_by_the_library(HOLDER_MANIFEST, &[], &["m::t"], &[own]);
    assert_eq!(admitted, Ok(Vec::new()));
    let binary = control("only::binary", "assert!(binary())");
    let refused = held_by_the_library(HOLDER_MANIFEST, &[], &["only::binary"], &[binary]);
    let absent =
        "only::binary is no #[test] fn under its module path in the target k of the k sources";
    let text = "'assert!(binary())' is absent from the attributes and body of only::binary";
    let expected = [
        ("nonexistent-test", absent),
        ("nonexistent-test", absent),
        ("missing-violation", text),
    ];
    let expected = expected.map(|(code, reason)| (code.to_owned(), reason.to_owned()));
    assert_eq!(refused, Ok(expected.to_vec()));
    let elsewhere = format!("{HOLDER_MANIFEST}\n[lib]\npath = \"src/actual.rs\"\n");
    let refused = held_by_the_library(&elsewhere, &[], &["m::t"], &[]);
    let rooted = "m::t is listed for the target k of crate k, and the manifest of k roots its \
                  library at src/actual.rs";
    let expected = [("nonexistent-test".to_owned(), rooted.to_owned())];
    assert_eq!(refused, Ok(expected.to_vec()));
    let both = [
        ("crates/k/src/lib.rs", "mod twice;\n"),
        ("crates/k/src/twice.rs", "#[test]\nfn t() {}\n"),
        ("crates/k/src/twice/mod.rs", "#[test]\nfn t() {}\n"),
    ];
    let fault = held_by_the_library(HOLDER_MANIFEST, &both, &["twice::t"], &[]).unwrap_err();
    let words = fault.to_string();
    assert!(words.contains("crates/k/src/twice.rs"), "{words}");
}

/// An inventory with no holder and no committed list: each lane's own entry says where its
/// tests stand. The `loom` module names the target `k`, the `asan` entry lists its tests for
/// the target `k`, the `qemu` entry and the qualified lane `nightly` name a crate and a
/// target, and the qualified lane `homeless` names neither.
const LANES: &str = r#"{"baseline": "b1",
  "loom": {"model": {"target": "k", "ignored": [],
                     "tests": ["m::model::holds", "m::model::absent"]}},
  "asan": {"targets": ["k"], "ignored": {},
           "required": {"k": {"modules": ["m"], "tests": ["m::sanitized", "m::elsewhere"]}}},
  "qemu": {"crate": "k", "target": "k", "tests": ["m::t", "m::elsewhere"]},
  "qualified": {
    "nightly": {"crate": "k", "target": "unit",
                "rows": [{"tests": ["m::nightly", "m::elsewhere"]}]},
    "homeless": {"rows": [{"tests": ["m::t"]}]}},
  "ordinary": {"k": {"targets": ["k", "unit"], "ignored": {}},
               "aux": {"targets": ["aux"], "ignored": {}}}}"#;

/// The sources of [`LANES`]. The library of `k` holds `m::t`, a test under the `loom` lane's
/// build alone and a test under the `asan` lane's build alone, and its target `unit` holds
/// `m::nightly`. The library of `aux`, which no entry names, holds a test at each path that
/// the lanes cite and `k` lacks, with the text their controls ask for.
const LANES_SOURCES: [(&str, &str); 5] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        concat!(
            "mod m {\n    #[test]\n    fn t() {\n        assert!(library())\n    }\n\n",
            "    #[cfg(all(test, loom))]\n    mod model {\n        #[test]\n",
            "        fn holds() {\n            assert!(model())\n        }\n    }\n\n",
            "    #[cfg(kestrike_asan)]\n    #[test]\n    fn sanitized() {\n",
            "        assert!(report())\n    }\n}\n",
        ),
    ),
    (
        "crates/k/tests/unit.rs",
        "mod m {\n    #[test]\n    fn nightly() {\n        assert!(unit())\n    }\n}\n",
    ),
    ("crates/aux/Cargo.toml", "[package]\nname = \"aux\"\n"),
    (
        "crates/aux/src/lib.rs",
        concat!(
            "mod m {\n    #[test]\n    fn elsewhere() {\n        assert!(decoy())\n    }\n\n",
            "    mod model {\n        #[test]\n        fn absent() {\n",
            "            assert!(decoy())\n        }\n    }\n}\n",
        ),
    ),
];

/// The refusals of the one record of `job` that cites `tests` with `controls` under [`LANES`],
/// by their codes of a test and of a violation: the job's module is `model` for `loom`.
fn by_its_lane(job: &str, tests: &[&str], controls: &[String]) -> Vec<(String, String)> {
    let qualified = ["nightly", "homeless"];
    by_a_lane(LANES, &LANES_SOURCES, &qualified, job, tests, controls)
}

/// The refusals of the one record of `job` that cites `tests` with `controls` under
/// `inventory`, whose qualified lanes are `qualified`, in a checkout of `sources`, by their
/// codes of a test and of a violation. A `job` written `loom/<module>` is a `loom` record of
/// that module, and the plain job `loom` one of the module `model`. The checkout's lane
/// script runs the library of the crate that [`lane_library`] reads from the inventory.
fn by_a_lane(
    inventory: &str,
    sources: &[(&str, &str)],
    qualified: &[&str],
    job: &str,
    tests: &[&str],
    controls: &[String],
) -> Vec<(String, String)> {
    let library = lane_library(&json::parse(inventory).unwrap());
    let cited = (job, tests, controls);
    by_the_command(inventory, sources, qualified, cited, &library)
}

/// [`by_a_lane`] for a checkout whose lane script runs the library of the crate `library`
/// for the lanes `miri`, `sweep` and `qemu`, whatever the inventory's entries name; `cited`
/// is the record's job, its tests and its controls.
fn by_the_command(
    inventory: &str,
    sources: &[(&str, &str)],
    qualified: &[&str],
    cited: (&str, &[&str], &[String]),
    library: &str,
) -> Vec<(String, String)> {
    commanded(inventory, sources, qualified, cited, library).unwrap()
}

/// What [`by_the_command`] unwraps: the refusals, or the fault that ends the judgment.
fn commanded(
    inventory: &str,
    sources: &[(&str, &str)],
    qualified: &[&str],
    cited: (&str, &[&str], &[String]),
    library: &str,
) -> Result<Vec<(String, String)>, Fault> {
    let mut kept = of_the_record(inventory, sources, qualified, cited, library)?;
    kept.retain(|(code, _)| ["nonexistent-test", "missing-violation"].contains(&&**code));
    Ok(kept)
}

/// The refusals of the one record that [`by_the_command`] judges, under every code, or the
/// fault that ends the judgment.
fn of_the_record(
    inventory: &str,
    sources: &[(&str, &str)],
    qualified: &[&str],
    (job, tests, controls): (&str, &[&str], &[String]),
    library: &str,
) -> Result<Vec<(String, String)>, Fault> {
    let (job, module) = match job.split_once('/') {
        Some((job, module)) => (job, Some(module)),
        None => (job, (job == "loom").then_some("model")),
    };
    let cited: Vec<String> = tests.iter().map(|test| format!("\"{test}\"")).collect();
    let (cited, controls) = (cited.join(", "), controls.join(", "));
    let mut record = record(
        "a",
        job,
        &format!("[{cited}]"),
        &format!("[{controls}]"),
        "r",
    );
    if let Some(module) = module {
        record = record.replacen('{', &format!("{{\"module\": \"{module}\", "), 1);
    }
    let top = Scratch::new("catalog-lanes");
    for (name, text) in sources {
        let path = top.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let inventory = json::parse(inventory).unwrap();
    let catalog = format!(r#"{{"baseline": "b1", "records": [{record}]}}"#);
    let quint = listing(&top, "[]");
    let qualified: Vec<Text> = qualified.iter().map(|lane| Text::from(*lane)).collect();
    let declaration = QuintDeclaration::new(&top.0);
    let mut judge =
        Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &qualified).running(library);
    let jobs = lane_jobs();
    let refusals = judge.refusals(&json::parse(&catalog).unwrap(), &jobs);
    let kept = refusals?
        .into_iter()
        .filter(|refusal| refusal.record == Value::String(Text::from("a")));
    Ok(kept
        .map(|refusal| (refusal.code.to_owned(), refusal.reason.to_string()))
        .collect())
}

/// A citation that no holder answers for and no committed list holds is read from the target
/// that the entry of its own lane names, under that lane's build, or it is refused: no
/// function is left unasked and no text is searched among the crates. A test of the `loom`
/// module's target under `cfg(all(test, loom))`, the `qemu` entry's test and the qualified
/// lane's test in its own target
/// are admitted with their controls. A test of the `asan` target under the kernel's sanitizer
/// flag is refused in the crate `k`, whose build sets no such flag. A name that the lane's
/// entry lists and its target does
/// not declare is refused with the target and the crate, and a control on it has no text,
/// though the library of a crate that no entry names holds a test of that path with the
/// control's violation. A lane whose entry names no crate and no target has no source to
/// read: its citation is refused.
#[test]
fn a_citation_that_no_list_places_is_read_from_the_target_its_lane_s_entry_names_or_refused() {
    let absent = [
        ("loom", "m::model::absent", "library"),
        ("asan", "m::elsewhere", "target k"),
        ("qemu", "m::elsewhere", "library"),
        ("nightly", "m::elsewhere", "target unit"),
    ];
    for (job, test, target) in absent {
        let place = "is no #[test] fn under its module path in the";
        let name = format!("{test} {place} {target} of the k sources");
        let text = format!("'assert!(decoy())' is absent from the attributes and body of {test}");
        let expected = [
            ("nonexistent-test".to_owned(), name.clone()),
            ("nonexistent-test".to_owned(), name),
            ("missing-violation".to_owned(), text),
        ];
        let found = by_its_lane(job, &[test], &[control(test, "assert!(decoy())")]);
        assert_eq!(found, expected, "{job}");
    }
    let held = [
        ("loom", "m::model::holds", "assert!(model())"),
        ("qemu", "m::t", "assert!(library())"),
        ("nightly", "m::nightly", "assert!(unit())"),
    ];
    for (job, test, violation) in held {
        let found = by_its_lane(job, &[test], &[control(test, violation)]);
        assert_eq!(found, [], "{job}");
    }
    let sanitized = by_its_lane(
        "asan",
        &["m::sanitized"],
        &[control("m::sanitized", "assert!(report())")],
    );
    let codes: Vec<&str> = sanitized.iter().map(|(code, _)| &**code).collect();
    let refused = ["nonexistent-test", "nonexistent-test", "missing-violation"];
    assert_eq!(codes, refused);
    let unplaced = "m::t is placed by no required target and by no entry of the lane that cites \
                    it, so no source answers for it";
    let expected = [
        ("nonexistent-test".to_owned(), unplaced.to_owned()),
        ("nonexistent-test".to_owned(), unplaced.to_owned()),
    ];
    let found = by_its_lane(
        "homeless",
        &["m::t"],
        &[control("m::t", "assert!(library())")],
    );
    assert_eq!(found, expected);
}

/// An inventory in which holders and committed lists hold the ids that the lanes' records
/// cite. The library of `k` holds the `workspace` job and lists `m::held`, the target `other`
/// of `k` lists `m::listed`, and the library of `aux` lists `m::abroad` and `m::nightly`. The
/// qualified lane `nightly` names the target `unit` of `k`, the `asan` entry lists its tests
/// for `unit`, the fuzz lane `fuzzed` names no crate, and the `loom` modules `left` and
/// `right` list one id for the libraries of two crates, beside a module whose target is a
/// binary.
const ENTRIES: &str = r#"{"baseline": "b1",
  "loom": {
    "left": {"target": "k", "ignored": [], "tests": ["m::model::same", "m::model::own"]},
    "right": {"target": "aux", "ignored": [], "tests": ["m::model::same"]},
    "binned": {"target": "tool", "ignored": [], "tests": ["m::model::tooled"]}},
  "asan": {"targets": ["unit"], "ignored": {},
           "required": {"unit": {"modules": ["m"], "tests": ["m::held", "m::nightly"]}}},
  "qualified": {
    "nightly": {"crate": "k", "target": "unit",
                "rows": [{"tests": ["m::held", "m::listed", "m::abroad", "m::nightly"]}]},
    "fuzzed": {"rows": [{"tests": ["m::held"]}]}},
  "ordinary": {
    "k": {"targets": ["k", "unit", "other", "tool"], "ignored": {},
          "required": {"k": {"catalog": "workspace", "tests": ["m::held"]},
                       "other": {"tests": ["m::listed"]}}},
    "aux": {"targets": ["aux"], "ignored": {},
            "required": {"aux": {"tests": ["m::abroad", "m::nightly"]}}}}}"#;

/// The sources of [`ENTRIES`]. Each id that a holder or a committed list holds is a test of
/// that list's target, and only `m::nightly` is a test of the lane's own target `unit`.
const ENTRIES_SOURCES: [(&str, &str); 7] = [
    (
        "crates/k/Cargo.toml",
        "[package]\nname = \"k\"\n\n[[bin]]\nname = \"tool\"\npath = \"src/tool.rs\"\n",
    ),
    (
        "crates/k/src/lib.rs",
        concat!(
            "mod m {\n    #[test]\n    fn held() {\n        assert!(library())\n    }\n\n",
            "    #[cfg(loom)]\n    mod model {\n        #[test]\n        fn same() {\n",
            "            assert!(left())\n        }\n\n        #[test]\n        fn own() {\n",
            "            assert!(left())\n        }\n    }\n}\n",
        ),
    ),
    (
        "crates/k/src/tool.rs",
        concat!(
            "mod m {\n    #[cfg(loom)]\n    mod model {\n        #[test]\n",
            "        fn tooled() {\n            assert!(tool())\n        }\n    }\n}\n",
            "fn main() {}\n",
        ),
    ),
    (
        "crates/k/tests/unit.rs",
        "mod m {\n    #[test]\n    fn nightly() {\n        assert!(unit())\n    }\n}\n",
    ),
    (
        "crates/k/tests/other.rs",
        "mod m {\n    #[test]\n    fn listed() {\n        assert!(other())\n    }\n}\n",
    ),
    ("crates/aux/Cargo.toml", "[package]\nname = \"aux\"\n"),
    (
        "crates/aux/src/lib.rs",
        concat!(
            "mod m {\n    #[test]\n    fn abroad() {\n        assert!(aux())\n    }\n\n",
            "    #[test]\n    fn nightly() {\n        assert!(aux())\n    }\n\n",
            "    #[cfg(loom)]\n    mod model {\n        #[test]\n        fn same() {\n",
            "            assert!(right())\n        }\n    }\n}\n",
        ),
    ),
];

/// The refusals of the one record of `job` under [`ENTRIES`] that cites `test` with a control
/// on it that states `violation`.
fn by_an_entry(job: &str, test: &str, violation: &str) -> Vec<(String, String)> {
    let qualified = ["nightly", "fuzzed"];
    let controls = [control(test, violation)];
    by_a_lane(
        ENTRIES,
        &ENTRIES_SOURCES,
        &qualified,
        job,
        &[test],
        &controls,
    )
}

/// A lane with an entry of its own is placed by that entry, ahead of every holder and every
/// committed list: the entry says where the lane's command runs. An id that the holder of the
/// lane's own crate lists, one that the committed list of another target of that crate holds
/// and one that the list of another crate holds are each a test of that list's target and no
/// test of the lane's target: the lane's citation of each is refused in the lane's target,
/// with its control, where the holder or the list answered for it. A test of the lane's own
/// target is admitted from that target, though another crate's list holds its id too, and a
/// control that states the other crate's text is refused. A fuzz lane, whose entry names no
/// crate, places no test, and the `workspace` record of the holder's id is the holder's.
#[test]
fn a_lane_s_entry_places_its_citation_ahead_of_every_holder_and_committed_list() {
    let absent = |test: &str, violation: &str| {
        let place = "is no #[test] fn under its module path in the target unit of the k sources";
        let name = ("nonexistent-test".to_owned(), format!("{test} {place}"));
        let text = format!("'{violation}' is absent from the attributes and body of {test}");
        vec![name.clone(), name, ("missing-violation".to_owned(), text)]
    };
    for (test, violation) in [
        ("m::held", "assert!(library())"),
        ("m::listed", "assert!(other())"),
        ("m::abroad", "assert!(aux())"),
    ] {
        let found = by_an_entry("nightly", test, violation);
        assert_eq!(found, absent(test, violation), "{test}");
    }
    let found = by_an_entry("asan", "m::held", "assert!(library())");
    assert_eq!(found, absent("m::held", "assert!(library())"));
    for job in ["nightly", "asan"] {
        assert_eq!(
            by_an_entry(job, "m::nightly", "assert!(unit())"),
            [],
            "{job}"
        );
        let foreign = by_an_entry(job, "m::nightly", "assert!(aux())");
        let text = "'assert!(aux())' is absent from the attributes and body of m::nightly";
        let expected = [("missing-violation".to_owned(), text.to_owned())];
        assert_eq!(foreign, expected, "{job}");
    }
    let unplaced = "m::held is placed by no required target and by no entry of the lane that \
                    cites it, so no source answers for it";
    let unplaced = ("nonexistent-test".to_owned(), unplaced.to_owned());
    let found = by_an_entry("fuzzed", "m::held", "assert!(library())");
    assert_eq!(found, [unplaced.clone(), unplaced]);
    assert_eq!(
        by_an_entry("workspace", "m::held", "assert!(library())"),
        []
    );
}

/// A `loom` record is placed by the list of its own module, in the library of the crate that
/// declares the module's target: the lane's command runs that crate's library for the module.
/// One id that two modules of two crates list is each module's own test, with that module's
/// text, and an id that one module alone lists is its test. A module whose target is a binary
/// of its crate is refused: the command builds the library and never that target, though the
/// binary's root holds the test.
#[test]
fn a_loom_record_is_placed_by_its_own_module_in_the_library_of_the_module_s_crate() {
    assert_eq!(
        by_an_entry("loom/left", "m::model::same", "assert!(left())"),
        []
    );
    assert_eq!(
        by_an_entry("loom/right", "m::model::same", "assert!(right())"),
        []
    );
    assert_eq!(
        by_an_entry("loom/left", "m::model::own", "assert!(left())"),
        []
    );
    let crossed = by_an_entry("loom/left", "m::model::same", "assert!(right())");
    let text = "'assert!(right())' is absent from the attributes and body of m::model::same";
    assert_eq!(crossed, [("missing-violation".to_owned(), text.to_owned())]);
    let binary = "m::model::tooled is cited by a lane whose command runs one crate's library, \
                  and the lane's entry names the target tool of crate k, which is no library of \
                  that crate";
    let binary = ("nonexistent-test".to_owned(), binary.to_owned());
    let found = by_an_entry("loom/binned", "m::model::tooled", "assert!(tool())");
    assert_eq!(found, [binary.clone(), binary]);
}

/// An inventory whose lanes' entries place their tests in the crate `k`: the `miri` entry in
/// its library and the qualified lane `nightly` in the target `probe`.
const KINDS: &str = r#"{"baseline": "b1", "loom": {},
  "miri": {"crate": "k", "tests": ["m::holds"], "ignored": []},
  "qualified": {
    "nightly": {"crate": "k", "target": "probe", "rows": [{"tests": ["m::probed"]}]}},
  "ordinary": {"k": {"targets": ["k", "probe"], "ignored": {}}}}"#;

const KINDS_LIBRARY: (&str, &str) = (
    "crates/k/src/lib.rs",
    "mod m {\n    #[test]\n    fn holds() {\n        assert!(library())\n    }\n}\n",
);

const KINDS_FLAT: (&str, &str) = (
    "crates/k/tests/probe.rs",
    "mod m {\n    #[test]\n    fn probed() {\n        assert!(flat())\n    }\n}\n",
);

/// The sources of [`KINDS`] beside the library and the integration target: a binary that
/// Cargo infers under the library's key and a `[[bin]]` table `probe` at a file of `src`,
/// each with a test at the path a lane cites.
const KINDS_SOURCES: [(&str, &str); 3] = [
    (
        "crates/k/Cargo.toml",
        "[package]\nname = \"k\"\n\n[[bin]]\nname = \"probe\"\npath = \"src/probe.rs\"\n",
    ),
    (
        "crates/k/src/main.rs",
        "mod m {\n    #[test]\n    fn holds() {\n        assert!(binary())\n    }\n}\nfn main() {}\n",
    ),
    (
        "crates/k/src/probe.rs",
        "mod m {\n    #[test]\n    fn probed() {\n        assert!(probe())\n    }\n}\nfn main() {}\n",
    ),
];

/// A lane's command builds one kind of target, and its citation is rooted among the targets
/// of that kind. A lane that runs a crate's library reads the library beside the binary
/// that Cargo infers under the same key, with the library's text and never the binary's; in
/// a crate with no library both the citation and its control are refused, though the binary
/// holds a test of the cited path. A qualified lane whose entry names a key that a `[[bin]]`
/// table alone holds runs `--test` for it, which builds no such target: its citation and
/// its control are refused, though the binary's root holds the test. With the integration
/// target of that key beside the binary, the lane's citation is read from the flat file,
/// with that file's text.
#[test]
fn a_lane_s_citation_is_rooted_among_the_targets_of_the_kind_its_command_builds() {
    let judged =
        |beside: &[(&'static str, &'static str)], job: &str, test: &str, violation: &str| {
            let mut sources = KINDS_SOURCES.to_vec();
            sources.extend_from_slice(beside);
            let controls = [control(test, violation)];
            by_a_lane(KINDS, &sources, &["nightly"], job, &[test], &controls)
        };
    let library = [KINDS_LIBRARY];
    let found = judged(&library, "miri", "m::holds", "assert!(library())");
    assert_eq!(found, []);
    let other = "'assert!(binary())' is absent from the attributes and body of m::holds";
    let other = [("missing-violation".to_owned(), other.to_owned())];
    let found = judged(&library, "miri", "m::holds", "assert!(binary())");
    assert_eq!(found, other);
    let none = "m::holds is cited by a lane that runs the library of k, and the manifest of k \
                roots no library at src/lib.rs";
    let none = ("nonexistent-test".to_owned(), none.to_owned());
    let found = judged(&[], "miri", "m::holds", "assert!(binary())");
    assert_eq!(found, [none.clone(), none]);
    let unbuilt = "m::probed is listed for the target probe of crate k, and the manifest of k \
                   builds no test target probe at tests/probe.rs";
    let unbuilt = ("nonexistent-test".to_owned(), unbuilt.to_owned());
    let found = judged(&library, "nightly", "m::probed", "assert!(probe())");
    assert_eq!(found, [unbuilt.clone(), unbuilt]);
    let flat = [KINDS_LIBRARY, KINDS_FLAT];
    let found = judged(&flat, "nightly", "m::probed", "assert!(flat())");
    assert_eq!(found, []);
    let other = "'assert!(probe())' is absent from the attributes and body of m::probed";
    let other = [("missing-violation".to_owned(), other.to_owned())];
    let found = judged(&flat, "nightly", "m::probed", "assert!(probe())");
    assert_eq!(found, other);
}

/// An inventory whose `miri` and `qemu` entries name the crates and the target that a case
/// writes in the place of `MIRI`, `QEMU` and `TARGET`.
const COMMANDS: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {},
  "miri": {"crate": "MIRI", "tests": ["m::t"], "ignored": []},
  "miri_sweep": {"tests": ["m::t"]},
  "qemu": {"crate": "QEMU", "target": "TARGET", "tests": ["m::guest"]},
  "ordinary": {"kestrike": {"targets": ["kestrike", "unit"], "ignored": {}},
               "aux": {"targets": ["aux"], "ignored": {}}}}"#;

/// The sources of [`COMMANDS`]: the kernel's library, its integration target `unit` and the
/// library of `aux` each hold a test at the paths the lanes cite, each with a text of its own.
const COMMANDS_SOURCES: [(&str, &str); 5] = [
    (
        "crates/kestrike/Cargo.toml",
        "[package]\nname = \"kestrike\"\n",
    ),
    (
        "crates/kestrike/src/lib.rs",
        concat!(
            "mod m {\n    #[test]\n    fn t() {\n        assert!(kernel())\n    }\n\n",
            "    #[test]\n    #[ignore = \"needs a guest\"]\n    fn guest() {\n",
            "        assert!(kernel())\n    }\n}\n",
        ),
    ),
    (
        "crates/kestrike/tests/unit.rs",
        "mod m {\n    #[test]\n    fn guest() {\n        assert!(unit())\n    }\n}\n",
    ),
    ("crates/aux/Cargo.toml", "[package]\nname = \"aux\"\n"),
    (
        "crates/aux/src/lib.rs",
        concat!(
            "mod m {\n    #[test]\n    fn t() {\n        assert!(foreign())\n    }\n\n",
            "    #[test]\n    fn guest() {\n        assert!(foreign())\n    }\n}\n",
        ),
    ),
];

/// The refusals of the one record of `job` under [`COMMANDS`], with its `miri` entry naming
/// the crate `miri` and its `qemu` entry the target `target` of the crate `qemu`, that cites
/// `test` with a control on it that states `violation`. The checkout's lane script runs the
/// kernel's library, as the script of this repository does.
fn by_the_script(
    (miri, qemu, target): (&str, &str, &str),
    job: &str,
    test: &str,
    violation: &str,
) -> Vec<(String, String)> {
    use super::placement::LIBRARY_CRATE;

    let inventory = COMMANDS
        .replace("MIRI", miri)
        .replace("QEMU", qemu)
        .replace("TARGET", target);
    let controls = [control(test, violation)];
    let cited = (job, &[test][..], &controls[..]);
    by_the_command(&inventory, &COMMANDS_SOURCES, &[], cited, LIBRARY_CRATE)
}

/// The commands of the lanes `miri`, `sweep` and `qemu` run the library of one crate, which
/// the lane script names and no entry of the inventory moves. An entry that names another
/// crate is refused, though that crate's library holds a test of the cited path with the
/// control's text, and so is a `qemu` entry that names another target of the kernel than its
/// library. The kernel's library answers for each lane with no holder: for `qemu` with a
/// test that carries an ignore, which that lane's command selects.
#[test]
fn a_lane_that_runs_the_kernel_s_library_is_read_from_that_library_whatever_its_entry_names() {
    let kernel = ("kestrike", "kestrike", "kestrike");
    for job in ["miri", "sweep"] {
        assert_eq!(
            by_the_script(kernel, job, "m::t", "assert!(kernel())"),
            [],
            "{job}"
        );
        let moved = ("aux", "kestrike", "kestrike");
        let found = by_the_script(moved, job, "m::t", "assert!(foreign())");
        let foreign = "m::t is cited by a lane whose command runs the library of kestrike, and \
                       the lane's entry in the inventory names the crate aux";
        let foreign = ("nonexistent-test".to_owned(), foreign.to_owned());
        assert_eq!(found, [foreign.clone(), foreign], "{job}");
    }
    let found = by_the_script(kernel, "qemu", "m::guest", "assert!(kernel())");
    assert_eq!(found, []);
    let moved = ("kestrike", "aux", "aux");
    let found = by_the_script(moved, "qemu", "m::guest", "assert!(foreign())");
    let foreign = "m::guest is cited by a lane whose command runs the library of kestrike, and \
                   the lane's entry in the inventory names the crate aux";
    let foreign = ("nonexistent-test".to_owned(), foreign.to_owned());
    assert_eq!(found, [foreign.clone(), foreign]);
    let other = ("kestrike", "kestrike", "unit");
    let found = by_the_script(other, "qemu", "m::guest", "assert!(unit())");
    let target = "m::guest is cited by a lane whose command runs one crate's library, and the \
                  lane's entry names the target unit of crate kestrike, which is no library of \
                  that crate";
    let target = ("nonexistent-test".to_owned(), target.to_owned());
    assert_eq!(found, [target.clone(), target]);
}

/// The crate whose library the admission reads for the lanes `miri`, `sweep` and `qemu` is
/// the one this checkout's lane script gives their commands: the two commands under Miri and
/// the `qemu` lane's listing each select `-p <crate> --lib`.
#[test]
fn the_library_lanes_crate_is_the_one_the_lane_script_s_commands_select() {
    use super::placement::LIBRARY_CRATE;

    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let script = fs::read_to_string(top.join("scripts/rust-lane.sh")).unwrap();
    let selected = format!(" --locked -p {LIBRARY_CRATE} --lib");
    let under_miri = format!("miri test{selected} -- --exact");
    let runs: Vec<&str> = script
        .lines()
        .filter(|line| line.trim_start().starts_with("RUN=(") && line.contains(" miri test "))
        .collect();
    assert_eq!(runs.len(), 2, "{runs:?}");
    for run in runs {
        assert!(run.contains(&under_miri), "{run}");
    }
    let listed = format!("LIST=(deadline 15m \"${{STABLE_CARGO[@]}}\" test{selected})");
    let qemu = script
        .split_once("\nqemu() {\n")
        .expect("the qemu lane's function");
    let body = qemu.1.split_once("\n}\n").expect("the function's end").0;
    assert!(body.lines().any(|line| line.trim() == listed), "{listed}");
}

/// An inventory whose lanes each cite the tests of one library: the lanes that run it under
/// Miri, the `loom` module, the `asan` entry, the `qemu` entry, a qualified lane whose entry
/// names no `arch`, one that names `aarch64` and one that names an architecture no lane host
/// has.
const ARCHED: &str = r#"{"baseline": "b1",
  "miri": {"crate": "kestrike", "tests": ["m::arm", "m::intel"], "ignored": []},
  "miri_sweep": {"tests": ["m::arm", "m::intel"]},
  "qemu": {"crate": "kestrike", "target": "kestrike", "tests": ["m::arm", "m::intel"]},
  "loom": {"model": {"target": "kestrike", "ignored": [], "tests": ["m::arm", "m::intel"]}},
  "asan": {"targets": ["kestrike"], "ignored": {},
           "required": {"kestrike": {"modules": ["m"],
                              "tests": ["m::arm_sanitized", "m::intel_sanitized"]}}},
  "qualified": {
    "nightly": {"crate": "kestrike", "target": "kestrike", "rows": [{"tests": ["m::arm", "m::intel"]}]},
    "pinned": {"crate": "kestrike", "target": "kestrike", "arch": "aarch64",
               "rows": [{"tests": ["m::arm", "m::intel"]}]},
    "foreign": {"crate": "kestrike", "target": "kestrike", "arch": "riscv64",
                "rows": [{"tests": ["m::intel"]}]},
    "hosted": {"crate": "kestrike", "target": "kestrike", "rows": [{"tests": ["m::intel"]}]}},
  "ordinary": {"kestrike": {"targets": ["kestrike"], "ignored": {}}}}"#;

/// The sources of [`ARCHED`]: a test and a Kani harness that the build for each architecture
/// holds alone, and under the sanitizer's `cfg` a test for each architecture. Three parts
/// keep the path of each harness's attribute off every line of this file, which the census
/// of Kani harness files reads: the file holds a fixture's text and no harness.
const ARCHED_SOURCES: [(&str, &str); 3] = [
    (
        "crates/kestrike/Cargo.toml",
        "[package]\nname = \"kestrike\"\n",
    ),
    (
        "crates/kestrike/src/lib.rs",
        concat!(
            "mod m {\n",
            "    #[cfg(target_arch = \"aarch64\")]\n    #[test]\n    fn arm() {\n",
            "        assert!(arm_only())\n    }\n\n",
            "    #[cfg(target_arch = \"x86_64\")]\n    #[test]\n    fn intel() {\n",
            "        assert!(intel_only())\n    }\n\n",
            "    #[cfg(all(kestrike_asan, target_arch = \"aarch64\"))]\n    #[test]\n",
            "    fn arm_sanitized() {\n        assert!(arm_report())\n    }\n\n",
            "    #[cfg(all(kestrike_asan, target_arch = \"x86_64\"))]\n    #[test]\n",
            "    fn intel_sanitized() {\n        assert!(intel_report())\n    }\n\n",
            "    #[cfg(all(kani, target_arch = \"aarch64\"))]\n    #[kani",
            "::",
            "proof]\n",
            "    fn arm_harness() {\n        assert!(arm_proof())\n    }\n\n",
            "    #[cfg(all(kani, target_arch = \"x86_64\"))]\n    #[kani",
            "::",
            "proof]\n",
            "    fn intel_harness() {\n        assert!(intel_proof())\n    }\n}\n",
        ),
    ),
    (
        "verification/kani/expected.json",
        r#"{"package": "kestrike"}"#,
    ),
];

/// A lane whose command compiles one build is read for that build on the architecture of its
/// job's runner, and for no other. The jobs of `miri`, `sweep`, `loom`, `qemu`, `asan` and
/// `kani` run on x86-64 hosts: a test, a sanitizer's test and a harness that only the aarch64
/// build holds are refused, with their controls, and the ones the x86-64 build holds are
/// admitted. The `qemu` lane's command runs the workspace lane's plain test build on its
/// runner alone.
/// The sanitizer's test is admitted under the sanitizer's `cfg`, which the plain build does
/// not set. A qualified lane is read on its runner's architecture, or on the one its entry
/// names. Where nothing establishes the architecture, a job with no runner of a known
/// architecture or an entry that names one no lane host has, the citation is refused and no
/// build is read in its place.
#[test]
fn a_lane_s_record_is_read_for_the_one_build_its_command_compiles() {
    use super::lane::{Arch, Build};

    let qualified = ["nightly", "pinned", "foreign", "hosted"];
    let judged = |job: &str, test: &str, violation: &str| {
        let controls = [control(test, violation)];
        by_a_lane(ARCHED, &ARCHED_SOURCES, &qualified, job, &[test], &controls)
    };
    let absent = |test: &str, violation: &str, target: &str| {
        let place = "is no #[test] fn under its module path in the";
        let name = format!("{test} {place} {target} of the kestrike sources");
        let name = ("nonexistent-test".to_owned(), name);
        let text = format!("'{violation}' is absent from the attributes and body of {test}");
        vec![name.clone(), name, ("missing-violation".to_owned(), text)]
    };
    for job in ["miri", "sweep", "loom", "qemu"] {
        let refused = absent("m::arm", "assert!(arm_only())", "library");
        assert_eq!(
            judged(job, "m::arm", "assert!(arm_only())"),
            refused,
            "{job}"
        );
        assert_eq!(
            judged(job, "m::intel", "assert!(intel_only())"),
            [],
            "{job}"
        );
    }
    let refused = absent("m::arm", "assert!(arm_only())", "target kestrike");
    let found = judged("nightly", "m::arm", "assert!(arm_only())");
    assert_eq!(found, refused);
    let found = judged("nightly", "m::intel", "assert!(intel_only())");
    assert_eq!(found, []);
    let refused = absent(
        "m::arm_sanitized",
        "assert!(arm_report())",
        "target kestrike",
    );
    let found = judged("asan", "m::arm_sanitized", "assert!(arm_report())");
    assert_eq!(found, refused);
    let found = judged("asan", "m::intel_sanitized", "assert!(intel_report())");
    assert_eq!(found, []);
    // The entry's architecture is the lane's: the aarch64 lane holds the aarch64 test alone.
    assert_eq!(judged("pinned", "m::arm", "assert!(arm_only())"), []);
    let refused = absent("m::intel", "assert!(intel_only())", "target kestrike");
    assert_eq!(
        judged("pinned", "m::intel", "assert!(intel_only())"),
        refused
    );
    for job in ["foreign", "hosted"] {
        let found = judged(job, "m::intel", "assert!(intel_only())");
        let [(code, reason), ..] = &found[..] else {
            panic!("{job}: the citation is refused");
        };
        assert_eq!(code, "nonexistent-test", "{job}");
        let words = "nothing establishes that build's architecture";
        assert!(reason.contains(words), "{job}: {reason}");
        assert_eq!(found.len(), 3, "{job}: {found:?}");
    }
    // A harness of the `kani` lane is a case of the checker's declaration, and its control
    // is read from the library of the declaration's package under the lane's one build.
    let top = Scratch::new("catalog-arched");
    for (name, text) in ARCHED_SOURCES {
        let path = top.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let inventory = json::parse(ARCHED).unwrap();
    let quint = listing(&top, "[]");
    let declaration = QuintDeclaration::new(&top.0);
    let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
    let runner = lane_jobs().into_iter().find(|(job, _)| *job == "kani");
    let builds = judge.builds_of("kani", runner.and_then(|(_, job)| job.arch));
    let x86_64 = Build {
        arch: Arch::X86_64,
        mode: Mode::Kani,
    };
    assert_eq!(builds, Builds::One(x86_64));
    // The `qemu` lane's one build is the plain test build of its runner's architecture.
    let runner = lane_jobs().into_iter().find(|(job, _)| *job == "qemu");
    let arch = runner.and_then(|(_, job)| job.arch).expect("a runner");
    let plain = Build {
        arch,
        mode: Mode::Plain,
    };
    assert_eq!(judge.builds_of("qemu", Some(arch)), Builds::One(plain));
    let mut text = |harness: &str| {
        let harness = Text::from(harness);
        let text = judge.resolved_text(&harness, "kani", Resolved::Case, builds);
        text.unwrap().expect("a case has a text").to_string()
    };
    assert_eq!(text("m::arm_harness"), "");
    assert!(text("m::intel_harness").contains("assert!(intel_proof())"));
    for lane in ["miri", "sweep", "loom", "qemu", "asan", "kani"] {
        assert_eq!(judge.builds_of(lane, None), Builds::Unread, "{lane}");
    }
}

/// An inventory whose `asan` entry lists tests for the library of each package that sets a
/// sanitizer flag of its own: the shim's and the kernel's.
const SANITIZERS: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {},
  "asan": {"targets": ["spdk_sys", "kestrike"], "ignored": {},
           "required": {
             "spdk_sys": {"modules": ["shim_tests"],
                          "tests": ["shim_tests::own", "shim_tests::kernel_s"]},
             "kestrike": {"modules": ["m"], "tests": ["m::own", "m::shim_s"]}}},
  "ordinary": {"spdk-sys": {"targets": ["spdk_sys"], "ignored": {}},
               "kestrike": {"targets": ["kestrike"], "ignored": {}}}}"#;

/// The sources of [`SANITIZERS`]: each library holds a test under its own package's flag and
/// a test under the other package's.
const SANITIZERS_SOURCES: [(&str, &str); 4] = [
    (
        "crates/spdk-sys/Cargo.toml",
        "[package]\nname = \"spdk-sys\"\n",
    ),
    (
        "crates/spdk-sys/src/lib.rs",
        concat!(
            "mod shim_tests {\n    #[cfg(spdk_sys_asan)]\n    #[test]\n    fn own() {\n",
            "        assert!(shim_report())\n    }\n\n",
            "    #[cfg(kestrike_asan)]\n    #[test]\n    fn kernel_s() {\n",
            "        assert!(kernel_report())\n    }\n}\n",
        ),
    ),
    (
        "crates/kestrike/Cargo.toml",
        "[package]\nname = \"kestrike\"\n",
    ),
    (
        "crates/kestrike/src/lib.rs",
        concat!(
            "mod m {\n    #[cfg(kestrike_asan)]\n    #[test]\n    fn own() {\n",
            "        assert!(kernel_report())\n    }\n\n",
            "    #[cfg(spdk_sys_asan)]\n    #[test]\n    fn shim_s() {\n",
            "        assert!(shim_report())\n    }\n}\n",
        ),
    ),
];

/// The `asan` lane's build of a package sets the sanitizer flag of that package's own build
/// script. A test of the shim's library under the shim's flag and a test of the kernel's
/// library under the kernel's are admitted with their controls. A test under the other
/// package's flag stands behind a condition the build gives no answer for: it is refused,
/// and its control has no text.
#[test]
fn a_sanitizer_s_test_is_weighed_by_the_flag_of_the_package_it_is_placed_in() {
    let judged = |test: &str, violation: &str| {
        let controls = [control(test, violation)];
        by_a_lane(
            SANITIZERS,
            &SANITIZERS_SOURCES,
            &[],
            "asan",
            &[test],
            &controls,
        )
    };
    for (test, violation) in [
        ("shim_tests::own", "assert!(shim_report())"),
        ("m::own", "assert!(kernel_report())"),
    ] {
        assert_eq!(judged(test, violation), [], "{test}");
    }
    for (test, violation, place) in [
        (
            "shim_tests::kernel_s",
            "assert!(kernel_report())",
            "spdk_sys of the spdk-sys",
        ),
        (
            "m::shim_s",
            "assert!(shim_report())",
            "kestrike of the kestrike",
        ),
    ] {
        let name = "is no #[test] fn under its module path in the target";
        let name = format!("{test} {name} {place} sources");
        let name = ("nonexistent-test".to_owned(), name);
        let text = format!("'{violation}' is absent from the attributes and body of {test}");
        let expected = [name.clone(), name, ("missing-violation".to_owned(), text)];
        assert_eq!(judged(test, violation), expected, "{test}");
    }
}

/// The inventory of the cases on a target that runs its own harness: the holder's crate `k`
/// lists cases for its targets `probe` and `pro_be`.
const HARNESSES: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["own::t"]},
                     "probe": {"tests": ["m::t", "held::runs"]},
                     "pro_be": {"tests": ["held::keeps", "held::absent"]}},
        "ignored": {}}}}"#;

/// The root of the target `probe` of [`HARNESSES`], which runs its own harness. Its table of
/// cases names `m::t`, which runs `quiet`, a function with no violation, and `held::runs`,
/// which runs a function that holds one. A helper stands at `m::t` with a violation that
/// `quiet` lacks.
const HARNESS_ROOT: &str = concat!(
    "const CASES: [(&str, fn()); 2] = [(\"m::t\", quiet), (\"held::runs\", held::runs)];\n",
    "fn quiet() {}\n",
    "mod m {\n    pub fn t() {\n        assert!(wide())\n    }\n}\n",
    "mod held {\n    pub fn runs() {\n        assert!(probe())\n    }\n}\n",
    "fn run() {}\nfn main() {\n    run(&CASES);\n}\n",
);

/// The root of the target `pro_be` of [`HARNESSES`]: its table of cases names `held::keeps`.
const HYPHENATED_ROOT: &str = concat!(
    "const CASES: [(&str, fn()); 1] = [(\"held::keeps\", held::keeps)];\n",
    "mod held {\n    pub fn keeps() {\n        assert!(probe())\n    }\n}\n",
    "fn run() {}\nfn main() {\n    run(&CASES);\n}\n",
);

/// The sources of [`HARNESSES`]: the manifest of `k` declares the test targets `probe` and
/// `pro-be` with `harness = false`, the second by a name with a hyphen, whose executable key
/// is `pro_be`. The library of `aux`, a crate no list names, holds a plain function at
/// `m::t` with the violation of the helper at that path in `probe`.
const HARNESS_SOURCES: [(&str, &str); 6] = [
    (
        "crates/k/Cargo.toml",
        concat!(
            "[package]\nname = \"k\"\n\n",
            "[[test]]\nname = \"probe\"\npath = \"tests/probe.rs\"\nharness = false\n\n",
            "[[test]]\nname = \"pro-be\"\npath = \"tests/pro_be.rs\"\nharness = false\n",
        ),
    ),
    (
        "crates/k/src/lib.rs",
        "mod own {\n    #[test]\n    fn t() {\n        assert!(library())\n    }\n}\n",
    ),
    ("crates/k/tests/probe.rs", HARNESS_ROOT),
    ("crates/k/tests/pro_be.rs", HYPHENATED_ROOT),
    ("crates/aux/Cargo.toml", "[package]\nname = \"aux\"\n"),
    (
        "crates/aux/src/lib.rs",
        "mod m {\n    fn t() {\n        assert!(wide())\n    }\n}\n",
    ),
];

/// The refusals of one workspace record under [`HARNESSES`] that cites `tests` with `controls`.
fn harnessed(tests: &[&str], controls: &[String]) -> Vec<(String, String)> {
    let inventory = json::parse(HARNESSES).unwrap();
    let records = [cites("a", tests, controls)];
    of_record(&judged_in(&HARNESS_SOURCES, &inventory, &records), "a")
}

/// A control on a case of a target that runs its own harness is refused: the case runs the
/// function that its table's entry names, and no reader binds a case to that function, so no
/// function of the case's name answers for it. The case `m::t` runs `quiet`, which holds no
/// violation, while a helper at `m::t` of the same target and a plain function at `m::t` of
/// another crate both hold the text the control asks for. A control on a case whose function
/// holds its violation is refused with the same words. The cases are admitted where no
/// control stands on them, and a control on a test of the holder's library is judged in that
/// library.
#[test]
fn a_control_on_a_case_of_a_custom_harness_target_is_refused_for_want_of_its_function() {
    let unbound = |test: &str| {
        let reason = format!(
            "control {test} is on a case of a target that runs its own harness, and no reader \
             binds a case to the function that runs it"
        );
        vec![("missing-violation".to_owned(), reason)]
    };
    let helper = control("m::t", "assert!(wide())");
    assert_eq!(harnessed(&["m::t"], &[helper]), unbound("m::t"));
    let own = control("held::runs", "assert!(probe())");
    assert_eq!(harnessed(&["held::runs"], &[own]), unbound("held::runs"));
    assert_eq!(harnessed(&["m::t", "held::runs"], &[]), []);
    let library = control("own::t", "assert!(library())");
    assert_eq!(harnessed(&["own::t", "m::t"], &[library]), []);
}

/// A test table with `harness = false` is its target's by the executable key, the table's
/// name with `_` for each `-`, as the rooting finds the table. The cited case of the target
/// `pro_be`, whose table the manifest names `pro-be`, is asked of the table of cases in its
/// root and admitted, and a name that table lacks is refused as a case of it. A comparison
/// by the manifest's spelling would read the target as a libtest target and ask a test
/// function of a case string.
#[test]
fn a_custom_harness_table_whose_name_holds_a_hyphen_is_its_target_s_by_the_executable_key() {
    assert_eq!(harnessed(&["held::keeps"], &[]), []);
    let absent = "held::absent is listed for the target pro_be of crate k, and the table of \
                  cases in its root holds no such case";
    let expected = [("nonexistent-test".to_owned(), absent.to_owned())];
    assert_eq!(harnessed(&["held::absent"], &[]), expected);
}

const HARNESSED_HOLDER: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"probe": {"catalog": "workspace", "tests": ["held::runs", "m::t"]}},
        "ignored": {}}}}"#;

const HARNESSED_HOLDER_ROOT: &str = concat!(
    "const CASES: [(&str, fn()); 1] = [(\"held::runs\", held::runs)];\n",
    "mod held {\n    pub fn runs() {\n        assert!(probe())\n    }\n}\n",
    "mod m {\n    #[test]\n    fn t() {\n        assert!(wide())\n    }\n}\n",
    "fn run() {}\nfn main() {\n    run(&CASES);\n}\n",
);

fn held_by_a_harness(harness: &str, tests: &[&str], controls: &[String]) -> Vec<(String, String)> {
    let table = "[[test]]\nname = \"probe\"\npath = \"tests/probe.rs\"\n";
    let manifest = format!("[package]\nname = \"k\"\n\n{table}{harness}");
    let sources = [
        ("crates/k/Cargo.toml", manifest.as_str()),
        ("crates/k/tests/probe.rs", HARNESSED_HOLDER_ROOT),
    ];
    let inventory = json::parse(HARNESSED_HOLDER).unwrap();
    let records = [cites("a", tests, controls)];
    of_record(&judged_in(&sources, &inventory, &records), "a")
}

#[test]
fn a_holder_that_runs_its_own_harness_is_asked_of_its_table_of_cases() {
    let custom = "harness = false\n";
    assert_eq!(held_by_a_harness(custom, &["held::runs"], &[]), []);
    let absent = "m::t is listed for the target probe of crate k, and the table of cases in \
                  its root holds no such case";
    let absent = ("nonexistent-test".to_owned(), absent.to_owned());
    let function = held_by_a_harness(custom, &["m::t"], &[]);
    assert_eq!(function, std::slice::from_ref(&absent));
    let unbound = |test: &str| {
        let reason = format!(
            "control {test} is on a case of a target that runs its own harness, and no reader \
             binds a case to the function that runs it"
        );
        ("missing-violation".to_owned(), reason)
    };
    let wide = [control("m::t", "assert!(wide())")];
    let expected = [absent.clone(), unbound("m::t")];
    assert_eq!(held_by_a_harness(custom, &[], &wide), expected);
    let own = [control("held::runs", "assert!(probe())")];
    let expected = [unbound("held::runs")];
    assert_eq!(held_by_a_harness(custom, &[], &own), expected);
    for libtest in ["", "harness = true\n"] {
        let found = held_by_a_harness(libtest, &["m::t"], &wide);
        assert_eq!(found, [], "{libtest:?}");
        let place = "held::runs is no #[test] fn under its module path in the target probe of \
                     the k sources";
        let text = "'assert!(probe())' is absent from the attributes and body of held::runs";
        let expected = [
            ("nonexistent-test".to_owned(), place.to_owned()),
            ("missing-violation".to_owned(), text.to_owned()),
        ];
        let found = held_by_a_harness(libtest, &[], &own);
        assert_eq!(found, expected, "{libtest:?}");
    }
}

/// The inventory of the cases on a binary of another crate than the holder's: the crate
/// `far` lists a test and a case for its target `probe`, beside the holder's crate `k`.
const BINARY: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
  "far": {"required": {"probe": {"tests": ["phantom", "held::runs"]}}, "ignored": {}}}}"#;

/// A root whose `#[test]` function `phantom` libtest runs, and whose own `main` runs nothing.
const PHANTOM_ROOT: &str = "#[test]\nfn phantom() {\n    assert!(holds())\n}\n\nfn main() {}\n";

/// The function `phantom` of [`PHANTOM_ROOT`] beside a table of cases that the root's `main`
/// passes to a call: the table's one case is `held::runs`.
const PHANTOM_TABLE_ROOT: &str = concat!(
    "const CASES: [(&str, fn()); 1] = [(\"held::runs\", held::runs)];\n",
    "mod held {\n    pub fn runs() {\n        assert!(probe())\n    }\n}\n",
    "#[test]\nfn phantom() {\n    assert!(holds())\n}\n\nfn run() {}\nfn main() {\n    run(&CASES);\n}\n",
);

/// The refusals of one workspace record under [`BINARY`] that cites `tests` with `controls`,
/// or the fault that ends its judgment. The manifest of `far` holds `tables`, its files
/// `src/probe.rs` and `src/main.rs` hold `root`, and its file `src/unit.rs` a test `phantom`
/// of another body.
fn probed(
    tables: &str,
    root: &str,
    tests: &[&str],
    controls: &[String],
) -> Result<Vec<(String, String)>, Fault> {
    let manifest = format!("[package]\nname = \"far\"\n\n{tables}");
    let sources = [
        ROOTED_SOURCES[0],
        ROOTED_SOURCES[1],
        ("crates/far/Cargo.toml", manifest.as_str()),
        ("crates/far/src/lib.rs", "pub fn helper() {}\n"),
        ("crates/far/src/probe.rs", root),
        ("crates/far/src/main.rs", root),
        (
            "crates/far/src/unit.rs",
            "#[test]\nfn phantom() {\n    assert!(unit())\n}\n",
        ),
    ];
    let inventory = json::parse(BINARY).unwrap();
    let found = judging(&sources, &inventory, &[cites("a", tests, controls)])?;
    Ok(of_record(&found, "a"))
}

/// A binary whose `[[bin]]` table sets `harness = false` runs its own `main` as its test
/// executable, and libtest runs no function of it. A record of another crate that cites the
/// `#[test]` function `phantom` of such a binary, with a control whose violation the
/// function holds, is refused in the words of a test target with its harness off: the
/// binary's root is asked for its table of cases, and the function establishes no case, at
/// a file directly in `src` and at the crate's binary root alike.
/// Where the root holds a table that its `main` passes to a call, the table's case is
/// admitted and the function is no case of it. The same binary with its harness on, or with
/// no `harness` member, is a libtest target whose function is admitted, and with
/// `test = false` it builds no test executable and the citation has no target. The setting
/// is the binary's table's
/// alone: the test target of the binary's name, rooted at another file, is read from that
/// file as a libtest target beside a binary whose tests are off, and the two tables are
/// refused as two targets of one key where both build a test executable. A `harness` of the
/// `[[bin]]` table that is no boolean ends the judgment with a fault that names the table.
#[test]
fn a_cited_test_of_a_binary_that_runs_its_own_harness_is_asked_of_its_table_of_cases() {
    let binary =
        |members: &str| format!("[[bin]]\nname = \"probe\"\npath = \"src/probe.rs\"\n{members}");
    let held = [control("phantom", "assert!(holds())")];
    let cited = |tables: &str| probed(tables, PHANTOM_ROOT, &["phantom"], &held);
    let listed = "phantom is listed for the target probe of crate far";
    let absent = |words: &str| {
        let reason = format!("{listed}, and {words}");
        ("nonexistent-test".to_owned(), reason)
    };
    let unbound = "control phantom is on a case of a target that runs its own harness, and no \
                   reader binds a case to the function that runs it";
    let unbound = ("missing-violation".to_owned(), unbound.to_owned());
    let tableless = absent("its root declares no one table `const CASES`");
    let custom = Ok(vec![tableless.clone(), tableless, unbound]);
    assert_eq!(cited(&binary("harness = false\n")), custom);
    for libtest in ["", "harness = true\n"] {
        assert_eq!(cited(&binary(libtest)), Ok(Vec::new()), "{libtest:?}");
    }
    let unbuilt = absent("the manifest of far builds no test target probe at tests/probe.rs");
    let unbuilt = Ok(vec![unbuilt.clone(), unbuilt]);
    assert_eq!(cited(&binary("test = false\n")), unbuilt);
    let test = "[[test]]\nname = \"probe\"\npath = \"src/probe.rs\"\nharness = false\n";
    assert_eq!(cited(test), custom);
    let main = binary("").replace("src/probe.rs", "src/main.rs");
    assert_eq!(cited(&format!("{main}harness = false\n")), custom);
    assert_eq!(cited(&main), Ok(Vec::new()));

    let tabled = |tests: &[&str]| {
        let tables = binary("harness = false\n");
        probed(&tables, PHANTOM_TABLE_ROOT, tests, &[])
    };
    assert_eq!(tabled(&["held::runs"]), Ok(Vec::new()));
    let uncased = absent("the table of cases in its root holds no such case");
    assert_eq!(tabled(&["phantom"]), Ok(vec![uncased]));

    let unit = "[[test]]\nname = \"probe\"\npath = \"src/unit.rs\"\n\n";
    let apart = format!("{unit}{}", binary("test = false\nharness = false\n"));
    let own = [control("phantom", "assert!(unit())")];
    let found = probed(&apart, PHANTOM_ROOT, &["phantom"], &own);
    assert_eq!(found, Ok(Vec::new()));
    let other = "'assert!(holds())' is absent from the attributes and body of phantom";
    let other = ("missing-violation".to_owned(), other.to_owned());
    assert_eq!(cited(&apart), Ok(vec![other]));
    let both = format!("{unit}{}", binary("harness = false\n"));
    let twice = absent(
        "the manifest of far declares the target probe more than once: the [[test]] table \
         probe at src/unit.rs and the [[bin]] table probe at src/probe.rs",
    );
    assert_eq!(cited(&both), Ok(vec![twice.clone(), twice]));

    let fault = cited(&binary("harness = \"false\"\n")).unwrap_err();
    assert_eq!(fault.class(), "ValueError", "{fault}");
    let tail = "crates/far/Cargo.toml: the [[bin]] table probe holds a harness that is no boolean";
    assert!(fault.to_string().ends_with(tail), "{fault}");
}

/// A `[[test]]` table with `test = false` builds no test executable for a command that names
/// no kind, as `cargo test --workspace` names none. A record of another crate that cites a
/// `#[test]` function of such a target, with a control whose violation the function holds,
/// is refused for want of a test target, at the root of the crate's binary and at another
/// file directly in `src`: the function stands in a file that no such command builds for a
/// test. The same table with its tests on, or with no `test` member, is read from its root
/// and admitted, and a `test` member that is no boolean is refused with the table's name.
#[test]
fn a_cited_test_of_a_test_target_whose_tests_are_off_has_no_target_for_a_command_of_no_kind() {
    let held = [control("phantom", "assert!(holds())")];
    let cited = |path: &str, member: &str| {
        let table = format!("[[test]]\nname = \"probe\"\npath = \"{path}\"\n{member}");
        probed(&table, PHANTOM_ROOT, &["phantom"], &held)
    };
    let refused = |words: &str| {
        let listed = "phantom is listed for the target probe of crate far, and the manifest of far";
        let one = ("nonexistent-test".to_owned(), format!("{listed} {words}"));
        Ok(vec![one.clone(), one])
    };
    let unbuilt = refused("builds no test target probe at tests/probe.rs");
    let untyped = refused("gives the test target probe a test member that is no boolean");
    for path in ["src/main.rs", "src/probe.rs"] {
        assert_eq!(cited(path, "test = false\n"), unbuilt, "{path}");
        for on in ["", "test = true\n"] {
            assert_eq!(cited(path, on), Ok(Vec::new()), "{path} {on:?}");
        }
        assert_eq!(cited(path, "test = \"off\"\n"), untyped, "{path}");
    }
}

/// The inventory of the cases on the harness of a library: the crate `far` lists a test and
/// a case for its library, beside the holder's crate `k`.
const LIBRARY_LISTED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
  "far": {"required": {"far": {"tests": ["phantom", "held::runs"]}}, "ignored": {}}}}"#;

/// The refusals of one workspace record under [`LIBRARY_LISTED`] that cites `tests` with
/// `controls`, or the fault that ends its judgment. The crate `far` holds `manifest` and
/// each of `files`, named from its own directory.
fn of_far(
    manifest: &str,
    files: &[(&str, &str)],
    tests: &[&str],
    controls: &[String],
) -> Result<Vec<(String, String)>, Fault> {
    let named = files.iter().map(|(name, _)| format!("crates/far/{name}"));
    let named: Vec<String> = named.collect();
    let mut sources = vec![
        ROOTED_SOURCES[0],
        ROOTED_SOURCES[1],
        ("crates/far/Cargo.toml", manifest),
    ];
    let texts = files.iter().map(|(_, text)| *text);
    sources.extend(named.iter().map(String::as_str).zip(texts));
    let inventory = json::parse(LIBRARY_LISTED).unwrap();
    let found = judging(&sources, &inventory, &[cites("a", tests, controls)])?;
    Ok(of_record(&found, "a"))
}

/// The refusals of one workspace record under [`LIBRARY_LISTED`] that cites `tests` with
/// `controls`, or the fault that ends its judgment. The manifest of `far` holds `tables`,
/// its library holds `root`, and its file `src/unit.rs` a test `phantom` of another body.
fn of_the_library(
    tables: &str,
    root: &str,
    tests: &[&str],
    controls: &[String],
) -> Result<Vec<(String, String)>, Fault> {
    let manifest = format!("[package]\nname = \"far\"\n\n{tables}");
    let unit = "#[test]\nfn phantom() {\n    assert!(unit())\n}\n";
    let files = [("src/lib.rs", root), ("src/unit.rs", unit)];
    of_far(&manifest, &files, tests, controls)
}

/// An inventory whose lanes' entries place their tests in the crate `far`: the `miri` entry
/// in its library, and the qualified lane `nightly` in the target whose name stands in the
/// place of `TARGET`.
const HARNESS_LANES: &str = r#"{"baseline": "b1", "loom": {},
  "miri": {"crate": "far", "tests": ["phantom", "held::runs"], "ignored": []},
  "qualified": {
    "nightly": {"crate": "far", "target": "TARGET", "rows": [{"tests": ["phantom", "held::runs"]}]}},
  "ordinary": {"far": {"targets": ["far", "probe"], "ignored": {}}}}"#;

/// The refusals of the one record of the lane `job` that cites `test` with `controls` under
/// [`HARNESS_LANES`], whose lane `nightly` names `target`, in a checkout whose crate `far`
/// holds `tables` in its manifest and each of `files`.
fn by_a_lane_of_far(
    target: &str,
    tables: &str,
    files: &[(&str, &str)],
    job: &str,
    test: &str,
    controls: &[String],
) -> Vec<(String, String)> {
    let manifest = format!("[package]\nname = \"far\"\n\n{tables}");
    let mut sources = vec![("crates/far/Cargo.toml", manifest.as_str())];
    sources.extend_from_slice(files);
    let inventory = HARNESS_LANES.replace("TARGET", target);
    by_a_lane(&inventory, &sources, &["nightly"], job, &[test], controls)
}

/// A table that does not root a target sets no harness for it. A `[[test]]` table with
/// `test = false` and `harness = false` builds no test executable for a command that names
/// no kind, so the binary of its key, or the library of its key, is the one target of that
/// key and a libtest executable: its `#[test]` function is admitted with its control, and a
/// case of a table in its root, which libtest never runs, is refused as no test function.
/// A `--test` command builds the test table it names, whatever its `test` member says: for
/// a lane whose entry names that target, the table roots it and its root is asked for its
/// table of cases.
#[test]
fn a_table_that_roots_no_target_sets_no_harness_for_the_target_of_its_key() {
    let aside = |name: &str| {
        let members = "path = \"src/unit.rs\"\ntest = false\nharness = false\n\n";
        format!("[[test]]\nname = \"{name}\"\n{members}")
    };
    let held = [control("phantom", "assert!(holds())")];
    let function = |target: &str| {
        let place = format!(
            "held::runs is no #[test] fn under its module path in the target {target} of the \
             far sources"
        );
        Ok(vec![("nonexistent-test".to_owned(), place)])
    };
    let binary = "[[bin]]\nname = \"probe\"\npath = \"src/probe.rs\"\n";
    let beside = format!("{}{binary}", aside("probe"));
    let found = probed(&beside, PHANTOM_TABLE_ROOT, &["held::runs"], &[]);
    assert_eq!(found, function("probe"));
    let found = probed(&beside, PHANTOM_TABLE_ROOT, &["phantom"], &held);
    assert_eq!(found, Ok(Vec::new()));
    let library = aside("far");
    let found = of_the_library(&library, PHANTOM_TABLE_ROOT, &["held::runs"], &[]);
    assert_eq!(found, function("far"));
    let found = of_the_library(&library, PHANTOM_TABLE_ROOT, &["phantom"], &held);
    assert_eq!(found, Ok(Vec::new()));

    let files = [
        ("crates/far/src/lib.rs", "pub fn helper() {}\n"),
        ("crates/far/src/probe.rs", PHANTOM_ROOT),
        ("crates/far/src/unit.rs", PHANTOM_TABLE_ROOT),
    ];
    let found = by_a_lane_of_far("probe", &beside, &files, "nightly", "held::runs", &[]);
    assert_eq!(found, []);
    let uncased = "phantom is listed for the target probe of crate far, and the table of cases \
                   in its root holds no such case";
    let uncased = ("nonexistent-test".to_owned(), uncased.to_owned());
    let found = by_a_lane_of_far("probe", &beside, &files, "nightly", "phantom", &[]);
    assert_eq!(found, [uncased]);
}

/// A library whose `[lib]` table sets `harness = false` runs its own `main` as its test
/// executable, and libtest runs no function of it. A citation of its `#[test]` function
/// `phantom`, with a control whose violation the function holds, is refused in the words of
/// a test target with its harness off, at the place of a required target and at the place
/// of a lane that runs that crate's library, by the lane's own command and by a qualified
/// lane's entry: the library's root is asked for its table of cases, and the function
/// establishes no case. Where the root holds a table that its `main` passes to a call, the
/// table's case is admitted and the function beside it is no case of it. The same library
/// with its harness on, with no `harness` member or with no `[lib]` table is a libtest
/// target whose function is admitted. A `harness` of the `[lib]` table that is no boolean
/// ends the judgment with a fault that names the table.
#[test]
fn a_cited_test_of_a_library_that_runs_its_own_harness_is_asked_of_its_table_of_cases() {
    let guarded =
        "#[cfg(test)]\nfn main() {}\n\n#[test]\nfn phantom() {\n    assert!(holds())\n}\n";
    let off = "[lib]\nharness = false\n";
    let held = [control("phantom", "assert!(holds())")];
    let unbound = "control phantom is on a case of a target that runs its own harness, and no \
                   reader binds a case to the function that runs it";
    let unbound = ("missing-violation".to_owned(), unbound.to_owned());
    let absent = |head: &str, words: &str| {
        let reason = format!("phantom is {head}, and {words}");
        ("nonexistent-test".to_owned(), reason)
    };
    let tableless = "its root declares no one table `const CASES`";
    let uncased = "the table of cases in its root holds no such case";
    let libtest = ["", "[lib]\n", "[lib]\nharness = true\n"];

    let listed = "listed for the target far of crate far";
    let refused = absent(listed, tableless);
    let found = of_the_library(off, guarded, &["phantom"], &held);
    assert_eq!(found, Ok(vec![refused.clone(), refused, unbound.clone()]));
    for tables in libtest {
        let found = of_the_library(tables, guarded, &["phantom"], &held);
        assert_eq!(found, Ok(Vec::new()), "{tables:?}");
    }
    let found = of_the_library(off, PHANTOM_TABLE_ROOT, &["held::runs"], &[]);
    assert_eq!(found, Ok(Vec::new()));
    let found = of_the_library(off, PHANTOM_TABLE_ROOT, &["phantom"], &[]);
    assert_eq!(found, Ok(vec![absent(listed, uncased)]));
    let untyped = "[lib]\nharness = \"false\"\n";
    let fault = of_the_library(untyped, guarded, &["phantom"], &held).unwrap_err();
    assert_eq!(fault.class(), "ValueError", "{fault}");
    let tail = "crates/far/Cargo.toml: the [lib] table holds a harness that is no boolean";
    assert!(fault.to_string().ends_with(tail), "{fault}");

    let by = |tables: &str, root: &'static str, job: &str, test: &str, controls: &[String]| {
        let files = [("crates/far/src/lib.rs", root)];
        by_a_lane_of_far("far", tables, &files, job, test, controls)
    };
    let lane = "cited by a lane that runs the library of far";
    for (job, head) in [("miri", lane), ("nightly", listed)] {
        let refused = absent(head, tableless);
        let found = by(off, guarded, job, "phantom", &held);
        assert_eq!(found, [refused.clone(), refused, unbound.clone()], "{job}");
        for tables in libtest {
            let found = by(tables, guarded, job, "phantom", &held);
            assert_eq!(found, [], "{job} {tables:?}");
        }
        let found = by(off, PHANTOM_TABLE_ROOT, job, "held::runs", &[]);
        assert_eq!(found, [], "{job}");
        let found = by(off, PHANTOM_TABLE_ROOT, job, "phantom", &[]);
        assert_eq!(found, [absent(head, uncased)], "{job}");
    }
}

/// The inventory of the cases at a holder's place: the crate `k` holds the catalog's
/// `workspace` job in its library and lists a function and a case for it.
const HOLDER_LISTED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t", "held::runs"]}},
        "ignored": {}}}}"#;

/// The holder's function `m::t` of [`ROOTED_SOURCES`] beside a table of cases that the
/// root's `main` passes to a call: the table's one case is `held::runs`.
const HOLDER_TABLE_ROOT: &str = concat!(
    "const CASES: [(&str, fn()); 1] = [(\"held::runs\", held::runs)];\n",
    "mod held {\n    pub fn runs() {\n        assert!(probe())\n    }\n}\n",
    "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n}\n\n",
    "fn run() {}\nfn main() {\n    run(&CASES);\n}\n",
);

/// The refusals of one workspace record under [`HOLDER_LISTED`] that cites `tests` with
/// `controls`, or the fault that ends its judgment. The manifest of the holder's crate `k`
/// holds `tables`, and its library holds `root`.
fn of_the_holder(
    tables: &str,
    root: &str,
    tests: &[&str],
    controls: &[String],
) -> Result<Vec<(String, String)>, Fault> {
    let manifest = format!("[package]\nname = \"k\"\n\n{tables}");
    let sources = [
        ("crates/k/Cargo.toml", manifest.as_str()),
        ("crates/k/src/lib.rs", root),
    ];
    let inventory = json::parse(HOLDER_LISTED).unwrap();
    let found = judging(&sources, &inventory, &[cites("a", tests, controls)])?;
    Ok(of_record(&found, "a"))
}

/// A library whose `[lib]` table sets `test = false` builds no test executable for a command
/// that names no kind, as `cargo test --workspace` names none. A record that cites a test of
/// such a library is refused for want of a test target at a holder's place and at the place
/// of a required target, whatever the library's `harness` says: a case of the table that the
/// `main` of a library with its harness off passes to a call, a `#[test]` function beside
/// that table, and a `#[test]` function of a libtest library with a control whose violation
/// the function holds. A lane whose command names the library builds it whatever the member
/// says: there the case is admitted and the function beside it is no case of the table, and
/// the libtest library's function is admitted. The same library with its tests on, or with
/// no `test` member, is read from its root at each place, and a `test` member of `[lib]`
/// that is no boolean ends the judgment with a fault that names the table.
#[test]
fn a_cited_test_of_a_library_whose_tests_are_off_has_no_target_for_a_command_of_no_kind() {
    let guarded =
        "#[cfg(test)]\nfn main() {}\n\n#[test]\nfn phantom() {\n    assert!(holds())\n}\n";
    let both = "[lib]\nharness = false\ntest = false\n";
    let off = "[lib]\ntest = false\n";
    let held = [control("phantom", "assert!(holds())")];
    let own = [control("m::t", "assert!(true)")];
    let unbuilt = |test: &str, krate: &str| {
        let reason = format!(
            "{test} is listed for the target {krate} of crate {krate}, and the manifest of \
             {krate} builds no test target {krate} at tests/{krate}.rs"
        );
        ("nonexistent-test".to_owned(), reason)
    };
    let twice = |test: &str, krate: &str| Ok(vec![unbuilt(test, krate), unbuilt(test, krate)]);
    let holder = ROOTED_SOURCES[1].1;

    let found = of_the_library(both, PHANTOM_TABLE_ROOT, &["held::runs"], &[]);
    assert_eq!(found, Ok(vec![unbuilt("held::runs", "far")]));
    let found = of_the_library(both, PHANTOM_TABLE_ROOT, &["phantom"], &held);
    assert_eq!(found, twice("phantom", "far"));
    let found = of_the_holder(both, HOLDER_TABLE_ROOT, &["held::runs"], &[]);
    assert_eq!(found, Ok(vec![unbuilt("held::runs", "k")]));
    let found = of_the_holder(both, HOLDER_TABLE_ROOT, &["m::t"], &own);
    assert_eq!(found, twice("m::t", "k"));
    let found = of_the_library(off, guarded, &["phantom"], &held);
    assert_eq!(found, twice("phantom", "far"));
    let found = of_the_holder(off, holder, &["m::t"], &own);
    assert_eq!(found, twice("m::t", "k"));
    for on in ["[lib]\ntest = true\n", "[lib]\n"] {
        let found = of_the_library(on, guarded, &["phantom"], &held);
        assert_eq!(found, Ok(Vec::new()), "{on:?}");
        let found = of_the_holder(on, holder, &["m::t"], &own);
        assert_eq!(found, Ok(Vec::new()), "{on:?}");
    }
    let untyped = "[lib]\ntest = \"false\"\n";
    let tail = "Cargo.toml: the [lib] table holds a test member that is no boolean";
    for fault in [
        of_the_library(untyped, guarded, &["phantom"], &held),
        of_the_holder(untyped, holder, &["m::t"], &own),
    ] {
        let fault = fault.unwrap_err();
        assert_eq!(fault.class(), "ValueError", "{fault}");
        assert!(fault.to_string().ends_with(tail), "{fault}");
    }

    let by = |tables: &str, root: &'static str, job: &str, test: &str, controls: &[String]| {
        let files = [("crates/far/src/lib.rs", root)];
        by_a_lane_of_far("far", tables, &files, job, test, controls)
    };
    let lane = "cited by a lane that runs the library of far";
    let listed = "listed for the target far of crate far";
    for (job, head) in [("miri", lane), ("nightly", listed)] {
        let found = by(both, PHANTOM_TABLE_ROOT, job, "held::runs", &[]);
        assert_eq!(found, [], "{job}");
        let uncased =
            format!("phantom is {head}, and the table of cases in its root holds no such case");
        let found = by(both, PHANTOM_TABLE_ROOT, job, "phantom", &[]);
        assert_eq!(found, [("nonexistent-test".to_owned(), uncased)], "{job}");
        for libtest in [off, "[lib]\ntest = true\n"] {
            let found = by(libtest, guarded, job, "phantom", &held);
            assert_eq!(found, [], "{job} {libtest:?}");
        }
    }
}

/// Beside a library whose tests are off, a `[[test]]` or a `[[bin]]` table of the library's
/// key is the one target of that key for a command that names no kind, and it answers by its
/// own setting: its `#[test]` function is admitted with a control whose violation that
/// function holds, and a control on the body of the library's function of the same name is
/// refused. The library's `harness` sets nothing for it. With its own harness off the table's
/// root is asked for its table of cases, and with its own tests off the key has no target.
/// While the library's tests are on, the two are refused as two targets of one key.
#[test]
fn a_table_beside_a_library_whose_tests_are_off_answers_by_its_own_setting() {
    let guarded =
        "#[cfg(test)]\nfn main() {}\n\n#[test]\nfn phantom() {\n    assert!(holds())\n}\n";
    let held = [control("phantom", "assert!(holds())")];
    let own = [control("phantom", "assert!(unit())")];
    let listed = "phantom is listed for the target far of crate far, and";
    let absent = |words: &str| ("nonexistent-test".to_owned(), format!("{listed} {words}"));
    let other = "'assert!(holds())' is absent from the attributes and body of phantom";
    let other = ("missing-violation".to_owned(), other.to_owned());
    let unbound = "control phantom is on a case of a target that runs its own harness, and no \
                   reader binds a case to the function that runs it";
    let unbound = ("missing-violation".to_owned(), unbound.to_owned());
    for kind in ["test", "bin"] {
        let cited = |library: &str, members: &str, controls: &[String]| {
            let table = format!("[[{kind}]]\nname = \"far\"\npath = \"src/unit.rs\"\n{members}");
            let tables = format!("[lib]\n{library}\n{table}");
            of_the_library(&tables, guarded, &["phantom"], controls)
        };
        assert_eq!(cited("test = false\n", "", &own), Ok(Vec::new()), "{kind}");
        let found = cited("test = false\n", "", &held);
        assert_eq!(found, Ok(vec![other.clone()]), "{kind}");
        let found = cited("test = false\nharness = false\n", "", &own);
        assert_eq!(found, Ok(Vec::new()), "{kind}");
        let tableless = absent("its root declares no one table `const CASES`");
        let found = cited("test = false\n", "harness = false\n", &own);
        let custom = vec![tableless.clone(), tableless, unbound.clone()];
        assert_eq!(found, Ok(custom), "{kind}");
        let unbuilt = absent("the manifest of far builds no test target far at tests/far.rs");
        let found = cited("test = false\n", "test = false\n", &own);
        assert_eq!(found, Ok(vec![unbuilt.clone(), unbuilt]), "{kind}");
        let twice = absent(&format!(
            "the manifest of far declares the target far more than once: its library and the \
             [[{kind}]] table far at src/unit.rs"
        ));
        let found = cited("", "", &own);
        assert_eq!(found, Ok(vec![twice.clone(), twice]), "{kind}");
    }
}

/// Beside a library whose tests are off, a `[[test]]` or a `[[bin]]` table of the library's
/// key that sets `harness = false` is the one target of that key and runs its own `main`. A
/// case of the table that its root's `main` passes to a call is admitted, and the `#[test]`
/// function beside that table, which no libtest runs there, is refused as no case of it.
#[test]
fn a_custom_harness_table_beside_a_library_whose_tests_are_off_answers_for_its_own_case() {
    let library = "#[test]\nfn phantom() {\n    assert!(unit())\n}\n";
    let uncased = "phantom is listed for the target far of crate far, and the table of cases in \
                   its root holds no such case";
    let uncased = ("nonexistent-test".to_owned(), uncased.to_owned());
    for kind in ["test", "bin"] {
        let table = format!("[[{kind}]]\nname = \"far\"\npath = \"src/unit.rs\"\n");
        let manifest =
            format!("[package]\nname = \"far\"\n\n[lib]\ntest = false\n\n{table}harness = false\n");
        let files = [("src/lib.rs", library), ("src/unit.rs", PHANTOM_TABLE_ROOT)];
        let found = of_far(&manifest, &files, &["held::runs"], &[]);
        assert_eq!(found, Ok(Vec::new()), "{kind}");
        let found = of_far(&manifest, &files, &["phantom"], &[]);
        assert_eq!(found, Ok(vec![uncased.clone()]), "{kind}");
    }
}

/// Cargo discovers a test file or a binary that no table names only while the discovery of
/// its kind is on. `autotests` or `autobins` decides where `[package]` writes it. Where it
/// does not, the discovery is on in a manifest that writes no `test` or `bin` member of that
/// kind and under an edition of 2018 or later; under the 2015 edition, which a manifest with
/// no `edition` has, a `[[test]]` or `[[bin]]` table of any name, as an empty array of that
/// kind, turns it off. Beside a library whose tests are off, the file inferred for the
/// library's key is the one target of that key where the build discovers it: its `#[test]`
/// function is admitted with a control whose violation that function holds, and a control
/// on the body of the library's function of the same name is refused. Where the build
/// discovers no such file the key has no target, and the cited test is refused for want of
/// one. A table of the other kind turns nothing off, and an edition that the workspace gives
/// is read as the 2015 edition, since the reader follows no inheritance.
#[test]
fn an_inferred_file_is_the_target_of_its_key_only_where_the_build_discovers_it() {
    let library = "#[test]\nfn phantom() {\n    assert!(unit())\n}\n";
    let held = [control("phantom", "assert!(holds())")];
    let own = [control("phantom", "assert!(unit())")];
    let unbuilt = "phantom is listed for the target far of crate far, and the manifest of far \
                   builds no test target far at tests/far.rs";
    let unbuilt = ("nonexistent-test".to_owned(), unbuilt.to_owned());
    let refused = Ok(vec![unbuilt.clone(), unbuilt]);
    let other = "'assert!(unit())' is absent from the attributes and body of phantom";
    let other = ("missing-violation".to_owned(), other.to_owned());
    let tested = "[[test]]\nname = \"other\"\npath = \"tests/other.rs\"\n";
    let binary = "[[bin]]\nname = \"other\"\npath = \"src/other.rs\"\n";
    let kinds = [
        ("test", "autotests", "tests/far.rs", tested, binary),
        ("bin", "autobins", "src/main.rs", binary, tested),
    ];
    for (kind, member, inferred, table, unlike) in kinds {
        let cited = |head: &str, package: &str, tables: &str, controls: &[String]| {
            let manifest = format!(
                "{head}[package]\nname = \"far\"\n{package}\n[lib]\ntest = false\n\n{tables}"
            );
            let files = [
                ("src/lib.rs", library),
                (inferred, PHANTOM_ROOT),
                ("tests/other.rs", "#[test]\nfn runs() {}\n"),
                ("src/other.rs", "fn main() {}\n"),
            ];
            of_far(&manifest, &files, &["phantom"], controls)
        };
        let empty = format!("{kind} = []\n\n");
        let written = format!("{member} = true\n");
        let off = [
            ("", "", table),
            ("", "edition = \"2015\"\n", table),
            ("", "edition.workspace = true\n", table),
            (empty.as_str(), "", ""),
        ];
        for (head, package, tables) in off {
            let found = cited(head, package, tables, &held);
            assert_eq!(found, refused, "{kind} {head:?} {package:?} {tables:?}");
        }
        let on = [
            ("", "", ""),
            ("", "", unlike),
            ("", written.as_str(), table),
            ("", "edition = \"2018\"\n", table),
            ("", "edition = \"2021\"\n", table),
            ("", "edition = \"2024\"\n", table),
            (empty.as_str(), "edition = \"2021\"\n", ""),
        ];
        for (head, package, tables) in on {
            let found = cited(head, package, tables, &held);
            assert_eq!(
                found,
                Ok(Vec::new()),
                "{kind} {head:?} {package:?} {tables:?}"
            );
            let found = cited(head, package, tables, &own);
            let wrong = Ok(vec![other.clone()]);
            assert_eq!(found, wrong, "{kind} {head:?} {package:?} {tables:?}");
        }
    }
}

/// Cargo 1.99.0 stops on a written target table that it finds no one source for, and builds
/// no target of the package. A record that cites a test of such a package is refused at the
/// place of a required target, at a holder's place and for a lane whose command names a
/// test target, in words that name the table and the places read, and admitted once the
/// one file stands. Beside a library whose tests are off, the file inferred for the
/// library's key holds the cited function, and the manifest writes a `[[test]]`, `[[bin]]`,
/// `[[example]]` or `[[bench]]` table of another name: with no `path` and no file at either
/// place of its name or a file at both, with a `path` to an absent file, whatever the
/// table's `test` member says, and with a `path` to a directory. Under no edition a
/// `[[bench]]` table with no `path` is read at the same two places.
#[test]
fn a_cited_test_of_a_package_with_a_written_table_cargo_finds_no_file_for_is_refused() {
    let library = "#[test]\nfn phantom() {\n    assert!(unit())\n}\n";
    let held = [control("phantom", "assert!(holds())")];
    let refused = |test: &str, krate: &str, clause: &str| {
        let reason = format!(
            "{test} is listed for the target {krate} of crate {krate}, and the manifest of \
             {krate} {clause}"
        );
        let refusal = ("nonexistent-test".to_owned(), reason);
        Ok(vec![refusal.clone(), refusal])
    };
    let cited = |package: &str, inferred: &str, table: &str, others: &[(&str, &str)]| {
        let manifest =
            format!("[package]\nname = \"far\"\n{package}\n[lib]\ntest = false\n\n{table}");
        let mut files = vec![("src/lib.rs", library), (inferred, PHANTOM_ROOT)];
        files.extend_from_slice(others);
        of_far(&manifest, &files, &["phantom"], &held)
    };
    let kinds = [
        ("test", "tests", "tests/far.rs", ""),
        ("bin", "src/bin", "src/main.rs", "fn main() {}\n"),
        ("example", "examples", "tests/far.rs", "fn main() {}\n"),
        ("bench", "benches", "tests/far.rs", ""),
    ];
    for edition in ["2021", "2024"] {
        let package = format!("edition = \"{edition}\"\n");
        for (kind, directory, inferred, source) in kinds {
            let judged = |members: &str, others: &[&str]| {
                let table = format!("[[{kind}]]\nname = \"other\"\n{members}");
                let others: Vec<(&str, &str)> = others.iter().map(|file| (*file, source)).collect();
                cited(&package, inferred, &table, &others)
            };
            let shown = format!("{edition} {kind}");
            let flat = format!("{directory}/other.rs");
            let nested = format!("{directory}/other/main.rs");
            let (flat, nested) = (flat.as_str(), nested.as_str());
            let absent = format!(
                "gives the {kind} target other no path, where no regular file stands at {flat} \
                 or {nested}"
            );
            assert_eq!(
                judged("", &[]),
                refused("phantom", "far", &absent),
                "{shown}"
            );
            let twice = format!(
                "gives the {kind} target other no path, where a regular file stands at both \
                 {flat} and {nested}"
            );
            let found = judged("", &[flat, nested]);
            assert_eq!(found, refused("phantom", "far", &twice), "{shown}");
            assert_eq!(judged("", &[flat]), Ok(Vec::new()), "{shown}");
            assert_eq!(judged("", &[nested]), Ok(Vec::new()), "{shown}");

            let gone = format!("{directory}/gone.rs");
            let unrooted =
                format!("roots the {kind} target other at {gone}, where no regular file stands");
            for members in ["", "test = false\n", "test = true\n"] {
                let path = format!("path = \"{gone}\"\n{members}");
                let found = judged(&path, &[]);
                let expected = refused("phantom", "far", &unrooted);
                assert_eq!(found, expected, "{shown} {members:?}");
                let found = judged(&path, &[gone.as_str()]);
                assert_eq!(found, Ok(Vec::new()), "{shown} {members:?}");
            }

            if matches!(kind, "test" | "bin") {
                let at = format!("{directory}/gone");
                let path = format!("path = \"{at}\"\n");
                let inside = format!("{at}/part.rs");
                let unrooted =
                    format!("roots the {kind} target other at {at}, where no regular file stands");
                let found = judged(&path, &[inside.as_str()]);
                assert_eq!(found, refused("phantom", "far", &unrooted), "{shown}");
                assert_eq!(judged(&path, &[at.as_str()]), Ok(Vec::new()), "{shown}");
            }
        }
    }

    let bench = "[[bench]]\nname = \"other\"\n";
    let absent = "gives the bench target other no path, where no regular file stands at \
                  benches/other.rs or benches/other/main.rs";
    let found = cited("", "tests/far.rs", bench, &[]);
    assert_eq!(found, refused("phantom", "far", absent));
    let found = cited("", "tests/far.rs", bench, &[("benches/other.rs", "")]);
    assert_eq!(found, Ok(Vec::new()));

    let binary = "[[bin]]\nname = \"other\"\npath = \"src/bin/gone.rs\"\n";
    let root = ("crates/far/tests/probe.rs", PHANTOM_ROOT);
    let unrooted = "phantom is listed for the target probe of crate far, and the manifest of far \
                    roots the bin target other at src/bin/gone.rs, where no regular file stands";
    let unrooted = ("nonexistent-test".to_owned(), unrooted.to_owned());
    let found = by_a_lane_of_far("probe", binary, &[root], "nightly", "phantom", &held);
    assert_eq!(found, [unrooted.clone(), unrooted]);
    let standing = [root, ("crates/far/src/bin/gone.rs", "fn main() {}\n")];
    let found = by_a_lane_of_far("probe", binary, &standing, "nightly", "phantom", &held);
    assert_eq!(found, []);

    let holder = ROOTED_SOURCES[1].1;
    let own = [control("m::t", "assert!(true)")];
    let table = "[[example]]\nname = \"other\"\n";
    let absent = "gives the example target other no path, where no regular file stands at \
                  examples/other.rs or examples/other/main.rs";
    let found = of_the_holder(table, holder, &["m::t"], &own);
    assert_eq!(found, refused("m::t", "k", absent));
    let path = "[[test]]\nname = \"other\"\npath = \"tests/gone.rs\"\n";
    let unrooted = "roots the test target other at tests/gone.rs, where no regular file stands";
    let found = of_the_holder(path, holder, &["m::t"], &own);
    assert_eq!(found, refused("m::t", "k", unrooted));
}

/// The inventory of the case on a table of cases behind a gate: the holder's crate `k` lists
/// one case for each of four targets that run their own harness.
const TABLES: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["own::t"]},
                     "gated": {"tests": ["g::runs"]},
                     "attributed": {"tests": ["a::runs"]},
                     "placed": {"tests": ["p::runs", "p::absent"]},
                     "unweighed": {"tests": ["u::runs"]}},
        "ignored": {}}}}"#;

/// The root of a target of [`TABLES`]: a table of the one case `case` inside the module
/// `cases` under the attribute `gate`.
fn tabled(gate: &str, case: &str) -> String {
    format!(
        "{gate}\nmod cases {{\n    pub(super) const CASES: [(&str, fn()); 1] = \
         [(\"{case}\", runs)];\n    fn runs() {{}}\n}}\nfn run() {{}}\nfn main() {{\n    run(&cases::CASES);\n}}\n"
    )
}

/// A table of cases counts where the lane's build compiles it. A table inside a module that
/// no build compiles gives no case, and neither does a table whose own item carries an
/// attribute, which no reader weighs: a cited case of either is refused with the target, the
/// crate and the reason, since a case of a table that stands in no build is one that nothing
/// runs. A table inside a module under a gate that the lane's build holds gives its cases,
/// and a name it lacks is refused as a case of it. A module around the table under a
/// condition the build's tables give no answer for ends the judgment with the root's path.
#[test]
fn a_table_of_cases_counts_where_the_lane_s_build_compiles_it() {
    let manifest: String = ["gated", "attributed", "placed", "unweighed"]
        .iter()
        .map(|name| format!("\n[[test]]\nname = \"{name}\"\nharness = false\n"))
        .collect();
    let manifest = format!("[package]\nname = \"k\"\n{manifest}");
    let gated = tabled("#[cfg(any())]", "g::runs");
    let attributed = "#[cfg(any())]\nconst CASES: [(&str, fn()); 1] = [(\"a::runs\", runs)];\n\
                      fn runs() {}\nfn run() {}\nfn main() {\n    run(&CASES);\n}\n";
    let linux = "#[cfg(all(target_os = \"linux\", target_pointer_width = \"64\"))]";
    let placed = tabled(linux, "p::runs");
    let unweighed = tabled("#[cfg(feature = \"extra\")]", "u::runs");
    let sources = [
        ("crates/k/Cargo.toml", manifest.as_str()),
        (
            "crates/k/src/lib.rs",
            "mod own {\n    #[test]\n    fn t() {}\n}\n",
        ),
        ("crates/k/tests/gated.rs", gated.as_str()),
        ("crates/k/tests/attributed.rs", attributed),
        ("crates/k/tests/placed.rs", placed.as_str()),
        ("crates/k/tests/unweighed.rs", unweighed.as_str()),
    ];
    let inventory = json::parse(TABLES).unwrap();
    let judged = |test: &str| {
        let found = judging(&sources, &inventory, &[cites("a", &[test], &[])]);
        found.map(|found| of_record(&found, "a"))
    };
    let refused = |test: &str, target: &str, reason: &str| {
        let listed = format!("{test} is listed for the target {target} of crate k, and ");
        Ok(vec![("nonexistent-test".to_owned(), listed + reason)])
    };
    let left = "its root declares its table `const CASES` in a module that the build leaves out";
    assert_eq!(judged("g::runs"), refused("g::runs", "gated", left));
    let own = "its root declares its table `const CASES` behind an attribute of its own, \
               which the reader does not weigh";
    assert_eq!(judged("a::runs"), refused("a::runs", "attributed", own));
    assert_eq!(judged("p::runs"), Ok(Vec::new()));
    let absent = "the table of cases in its root holds no such case";
    assert_eq!(judged("p::absent"), refused("p::absent", "placed", absent));
    let fault = judged("u::runs").unwrap_err();
    let words = fault.to_string();
    assert!(words.contains("crates/k/tests/unweighed.rs"), "{words}");
}

const MAINS: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["own::t"]},
                     "idle": {"tests": ["i::runs"]},
                     "worker": {"tests": ["w::runs"]},
                     "swapped": {"tests": ["s::runs"]},
                     "headless": {"tests": ["h::runs"]}},
        "ignored": {}}}}"#;

/// A listed case counts only when the build selects a `main` that passes `cases::CASES` to a
/// call the reader recognizes.
#[test]
fn a_table_of_cases_counts_where_the_build_s_main_passes_it_to_a_call() {
    let manifest: String = ["idle", "worker", "swapped", "headless"]
        .iter()
        .map(|name| format!("\n[[test]]\nname = \"{name}\"\nharness = false\n"))
        .collect();
    let manifest = format!("[package]\nname = \"k\"\n{manifest}");
    let linux = "all(target_os = \"linux\", target_pointer_width = \"64\")";
    let table = |case: &str| {
        format!(
            "mod cases {{\n    pub(super) const CASES: [(&str, fn()); 1] = \
             [(\"{case}\", runs)];\n    fn runs() {{}}\n    pub(super) fn run() {{}}\n}}\n"
        )
    };
    let runs = "fn main() {\n    let args = arguments();\n    \
                std::process::exit(cases::run(&args, &cases::CASES, &cases::IGNORED));\n}\n";
    let idle = format!("{}fn main() {{}}\n", table("i::runs"));
    let worker = format!(
        "{}#[cfg({linux})]\n{runs}\n#[cfg(not({linux}))]\nfn main() {{}}\n",
        table("w::runs")
    );
    let swapped = format!(
        "{}#[cfg(not({linux}))]\n{runs}\n#[cfg({linux})]\nfn main() {{}}\n",
        table("s::runs")
    );
    let headless = table("h::runs");
    let sources = [
        ("crates/k/Cargo.toml", manifest.as_str()),
        (
            "crates/k/src/lib.rs",
            "mod own {\n    #[test]\n    fn t() {}\n}\n",
        ),
        ("crates/k/tests/idle.rs", idle.as_str()),
        ("crates/k/tests/worker.rs", worker.as_str()),
        ("crates/k/tests/swapped.rs", swapped.as_str()),
        ("crates/k/tests/headless.rs", headless.as_str()),
    ];
    let inventory = json::parse(MAINS).unwrap();
    let judged = |test: &str| {
        let found = judging(&sources, &inventory, &[cites("a", &[test], &[])]);
        of_record(&found.unwrap(), "a")
    };
    let refused = |test: &str, target: &str, reason: &str| {
        let listed = format!("{test} is listed for the target {target} of crate k, and ");
        vec![("nonexistent-test".to_owned(), listed + reason)]
    };
    let unpassed = "its root declares a `fn main` that passes its table to no call the reader \
                    reads: the body names `CASES` once, and `cases::CASES`, with or without a \
                    `&`, is a whole argument of a call by a plain path that is a statement of \
                    the body, or of such a call that is a whole argument of one, in a \
                    statement that holds no `<`; each other statement of the body is a `let` \
                    or opens with a plain path and its call or a method call on it, where the \
                    path opens with no keyword but `crate`, `self` or `super`; and a callee of \
                    one segment stands once in the body, whose code is ASCII";
    assert_eq!(judged("i::runs"), refused("i::runs", "idle", unpassed));
    assert_eq!(judged("w::runs"), []);
    assert_eq!(judged("s::runs"), refused("s::runs", "swapped", unpassed));
    let absent = "its root declares no one `fn main` at its own scope that the build compiles \
                  behind attributes the reader weighs";
    assert_eq!(judged("h::runs"), refused("h::runs", "headless", absent));
}

/// The inventory of the case on a case that its table names by a constant: the holder's
/// crate `k` lists the cases of two targets that run their own harness.
const NAMED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["own::t"]},
                     "rebound": {"tests": ["phantom::case", "actual::case"]},
                     "plain": {"tests": ["plain::case", "plain::absent"]}},
        "ignored": {}}}}"#;

/// A table that names a case by a constant gives that case where the build can bind the
/// name to nothing else. The root of `rebound` holds a constant `NAME` that no build
/// compiles beside a live `static` of the same name, and the target lists the static's
/// case: the reader binds neither, so a citation of the disabled constant's case is
/// refused, and so is one of the static's, each with the target, the crate and the
/// constant's name. The root of `plain` declares the one plain constant beside its table:
/// its case is admitted, and a name the table lacks is refused as a case of it.
#[test]
fn a_case_named_by_a_constant_counts_where_its_one_declaration_stands_plain_beside_the_table() {
    let manifest = "[package]\nname = \"k\"\n\n[[test]]\nname = \"rebound\"\nharness = false\n\n\
                    [[test]]\nname = \"plain\"\nharness = false\n";
    let rebound = "#[cfg(any())]\nconst NAME: &str = \"phantom::case\";\n\
                   static NAME: &str = \"actual::case\";\n\
                   const CASES: [(&str, fn()); 1] = [(NAME, run)];\nfn run() {}\nfn main() {\n    run(&CASES);\n}\n";
    let plain = "mod cases {\n    const NAME: &str = \"plain::case\";\n    \
                 pub(super) const CASES: [(&str, fn()); 1] = [(NAME, run)];\n    \
                 fn run() {}\n}\nfn run() {}\nfn main() {\n    run(&cases::CASES);\n}\n";
    let sources = [
        ("crates/k/Cargo.toml", manifest),
        (
            "crates/k/src/lib.rs",
            "mod own {\n    #[test]\n    fn t() {}\n}\n",
        ),
        ("crates/k/tests/rebound.rs", rebound),
        ("crates/k/tests/plain.rs", plain),
    ];
    let inventory = json::parse(NAMED).unwrap();
    let judged = |test: &str| {
        let found = judging(&sources, &inventory, &[cites("a", &[test], &[])]);
        of_record(&found.unwrap(), "a")
    };
    let refused = |test: &str, target: &str, reason: &str| {
        let listed = format!("{test} is listed for the target {target} of crate k, and ");
        vec![("nonexistent-test".to_owned(), listed + reason)]
    };
    let unbound = "its root names a case of its table `const CASES` by `NAME`, which is neither \
                   a string literal with no escape nor a string constant that the file declares \
                   once, in the table's scope, with no token of its item ahead of its \
                   visibility or its `const`, and behind no attribute";
    for test in ["phantom::case", "actual::case"] {
        assert_eq!(judged(test), refused(test, "rebound", unbound));
    }
    assert_eq!(judged("plain::case"), []);
    let absent = "the table of cases in its root holds no such case";
    let expected = refused("plain::absent", "plain", absent);
    assert_eq!(judged("plain::absent"), expected);
}

/// The inventory of the case on a qualifier ahead of a constant or of the table: the target
/// `probe` of the crate `k` runs its own harness, holds the `workspace` job and lists the
/// case.
const QUALIFIED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"probe": {"catalog": "workspace", "tests": ["phantom::case"]}},
        "ignored": {}}}}"#;

/// A constant binds, and the table is placed, only where its item starts behind the end of
/// an item or the opening of its scope. The qualifier `default` between an item's
/// attributes and its `const` cuts the item the reader starts at its visibility or its
/// keyword from its gate: a constant `NAME` that no build compiles, written
/// `default const`, `pub default const` or `pub(crate) default const` above the table that
/// names it, binds no case, and a table `default const CASES` that no build compiles is not
/// placed, so a citation of the case is refused as it is for the same texts without the
/// qualifier, whose gate the reader sees. The qualifier refuses a live table too, since the
/// reader does not read such an item whole. The plain constant and the plain table, with a
/// visibility or none, give the case.
#[test]
fn a_qualifier_ahead_of_a_constant_or_of_the_table_hides_no_gate_of_it() {
    let manifest = "[package]\nname = \"k\"\n\n[[test]]\nname = \"probe\"\npath = \
                    \"tests/probe.rs\"\nharness = false\n";
    let tail = "fn run() {}\nfn main() {\n    run(&CASES);\n}\n";
    let named = |head: &str| {
        let table = "const CASES: [(&str, fn()); 1] = [(NAME, run)];";
        format!("{head} NAME: &str = \"phantom::case\";\n{table}\n{tail}")
    };
    let own = |head: &str| {
        format!("{head} CASES: [(&str, fn()); 1] = [(\"phantom::case\", run)];\n{tail}")
    };
    let inventory = json::parse(QUALIFIED).unwrap();
    let judged = |root: &str| {
        let sources = [
            ("crates/k/Cargo.toml", manifest),
            ("crates/k/tests/probe.rs", root),
        ];
        let found = judging(&sources, &inventory, &[cites("a", &["phantom::case"], &[])]);
        of_record(&found.unwrap(), "a")
    };
    let refused = |reason: &str| {
        let listed = "phantom::case is listed for the target probe of crate k, and its root ";
        vec![("nonexistent-test".to_owned(), format!("{listed}{reason}"))]
    };
    let unbound = refused(
        "names a case of its table `const CASES` by `NAME`, which is neither a string literal \
         with no escape nor a string constant that the file declares once, in the table's \
         scope, with no token of its item ahead of its visibility or its `const`, and behind \
         no attribute",
    );
    for spelled in [
        "default const",
        "pub default const",
        "pub(crate) default const",
        "const",
        "pub(crate) const",
    ] {
        let gated = named(&format!("#[cfg(any())]\n{spelled}"));
        assert_eq!(judged(&gated), unbound, "{spelled}");
    }
    let behind = refused(
        "declares its table `const CASES` behind a token that neither ends an item nor opens \
         a scope, so the reader does not read the table's item whole",
    );
    assert_eq!(judged(&own("#[cfg(any())]\ndefault const")), behind);
    assert_eq!(judged(&own("default const")), behind);
    let attributed = refused(
        "declares its table `const CASES` behind an attribute of its own, which the reader \
         does not weigh",
    );
    assert_eq!(judged(&own("#[cfg(any())]\nconst")), attributed);
    for live in [
        named("const"),
        named("pub(crate) const"),
        own("const"),
        own("pub const"),
        format!("#![allow(dead_code)]\n{}", named("const")),
    ] {
        assert_eq!(judged(&live), [], "{live}");
    }
}

/// The inventory of the case on the gates of a module on the way: the holder `k` lists a
/// test below each gated module of its library.
const GATED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace",
      "tests": ["comma::t", "off::t", "linted::t", "applied::t"]}},
    "ignored": {}}}}"#;

/// The library of [`GATED`]: a module under a predicate that ends in a comma and holds in the
/// lane's build, one under such a predicate that does not hold, one under a `cfg_attr` that
/// applies a lint, and one under a `cfg_attr` that applies a `cfg`.
const GATED_LIBRARY: &str = concat!(
    "#[cfg(all(test, target_os = \"linux\",))]\nmod comma {\n    #[test]\n    fn t() {}\n}\n",
    "#[cfg(all(test, any(target_os = \"windows\", miri,),))]\n",
    "mod off {\n    #[test]\n    fn t() {}\n}\n",
    "#[cfg_attr(test, allow(dead_code))]\nmod linted {\n    #[test]\n    fn t() {}\n}\n",
    "#[cfg_attr(test, cfg(any()))]\nmod applied {\n    #[test]\n    fn t() {}\n}\n",
);

/// The gate of a module on the way is weighed for the lane's build as the build reads it. A
/// predicate with a trailing comma is a predicate: the module it holds for is followed and
/// its test admitted, and a test below a compound predicate that does not hold is refused
/// with its target and crate. A `cfg_attr` that applies a lint gates nothing. A `cfg_attr`
/// that applies a `cfg` is expanded by no reader: the citation below it ends the judgment
/// with the file's path, and is not read as though the module stood in the build.
#[test]
fn a_gate_on_the_way_with_a_trailing_comma_is_weighed_and_an_applied_cfg_is_refused() {
    let sources = [
        ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
        ("crates/k/src/lib.rs", GATED_LIBRARY),
    ];
    let inventory = json::parse(GATED).unwrap();
    let judged = |tests: &[&str]| {
        let found = judging(&sources, &inventory, &[cites("a", tests, &[])]);
        found.map(|found| of_record(&found, "a"))
    };
    assert_eq!(judged(&["comma::t", "linted::t"]), Ok(Vec::new()));
    let absent = "off::t is no #[test] fn under its module path in the target k of the k sources";
    let expected = [("nonexistent-test".to_owned(), absent.to_owned())];
    assert_eq!(judged(&["off::t"]), Ok(expected.to_vec()));
    let fault = judged(&["applied::t"]).unwrap_err();
    let words = fault.to_string();
    assert!(words.contains("crates/k/src/lib.rs"), "{words}");
}

/// A root of a kernel crate whose tests one `unit_test!` hands to one target: the module
/// tree, and behind it the declaration that brings in the unit-test attribute.
const SPLIT_ROOT: &str = "::core::include!(\"mod.rs\");\n\n#[cfg(test)]\n#[macro_use]\nextern crate unit_test_attribute;\n";

/// The modules that the source root's `mod.rs` of [`split_sources`] declares below its
/// `unit_test!`.
const SPLIT_MODULES: &str = "pub mod net;\nmod plain {\n    #[test]\n    fn t() {}\n}\n";

/// The sources of a kernel crate split as the selector's check reads `net`: the source
/// root's `mod.rs` hands every test to the library's root macro, `net/mod.rs`
/// declares `above_tests` ahead of its `unit_test!`, which hands the tests of each module
/// below it to `net_unit`, and `net/client.rs` defines a `unit_test!` of its own that hands
/// its tests to the macro `keeper` names. `plain` stands outside every split tree, and the
/// integration target `cli` has a root of its own that brings in no unit-test attribute.
fn split_sources(keeper: &str) -> Vec<(&'static str, String)> {
    let hands = |to: &str| {
        format!(
            "#[cfg(test)]\nmacro_rules! unit_test {{\n    ($($test:tt)*) => {{ $crate::{to}! {{ $($test)* }} }};\n}}\n"
        )
    };
    let manifest = "[package]\nname = \"kestrike\"\nedition = \"2024\"\n\n[[test]]\nname = \"net_unit\"\npath = \"src/net_unit.rs\"\n\n[[test]]\nname = \"cli\"\npath = \"tests/cli.rs\"\n";
    let net = format!(
        "#[cfg(test)]\nmod above_tests;\n\n{}\npub mod client;\n#[cfg(test)]\nmod moved_tests;\n",
        hands("net_unit_test")
    );
    let client = format!("{}\n#[test]\nfn kept() {{}}\n", hands(keeper));
    vec![
        ("crates/kestrike/Cargo.toml", manifest.to_owned()),
        ("crates/kestrike/src/lib.rs", SPLIT_ROOT.to_owned()),
        ("crates/kestrike/src/net_unit.rs", SPLIT_ROOT.to_owned()),
        (
            "crates/kestrike/src/mod.rs",
            format!("{}\n{SPLIT_MODULES}", hands("library_unit_test")),
        ),
        ("crates/kestrike/src/net/mod.rs", net),
        (
            "crates/kestrike/src/net/above_tests.rs",
            "#[test]\nfn kept_above() {}\n".to_owned(),
        ),
        ("crates/kestrike/src/net/client.rs", client),
        (
            "crates/kestrike/src/net/moved_tests.rs",
            "#[test]\nfn moved() {}\n".to_owned(),
        ),
        (
            "crates/kestrike/tests/cli.rs",
            "mod words {\n    #[test]\n    fn t() {}\n}\n".to_owned(),
        ),
    ]
}

/// An inventory that lists the tests of `library` in the kernel crate's library, the holder
/// of the `workspace` job, and those of `unit` in the dedicated target `target`. The lane
/// `miri`, whose command runs that library, lists the tests of `miri`.
fn split_inventory(library: &[&str], (target, unit): (&str, &[&str]), miri: &[&str]) -> Value {
    let listed = |tests: &[&str]| format!("{tests:?}");
    let inventory = format!(
        r#"{{"baseline": "b1", "loom": {{}}, "qualified": {{}},
             "miri": {{"crate": "kestrike", "tests": {}, "ignored": []}}, "ordinary": {{
             "kestrike": {{"required": {{"kestrike": {{"catalog": "workspace", "tests": {}}},
                                        "{target}": {{"tests": {}}}}},
                          "ignored": {{}}}}}}}}"#,
        listed(miri),
        listed(library),
        listed(unit)
    );
    json::parse(&inventory).unwrap()
}

/// The refusals of one `workspace` record that cites each test of `library` and of `unit`,
/// under [`split_inventory`] for them, in a checkout of `sources`.
fn split_judged(
    sources: &[(&str, String)],
    library: &[&str],
    (target, unit): (&str, &[&str]),
) -> Vec<(String, String)> {
    let sources: Vec<(&str, &str)> = sources
        .iter()
        .map(|(name, text)| (*name, &**text))
        .collect();
    let cited = [library, unit].concat();
    let inventory = split_inventory(library, (target, unit), &[]);
    let found = judged_in(&sources, &inventory, &[cites("a", &cited, &[])]);
    of_record(&found, "a")
}

/// The refusal of a unit test placed in `target`, whose build drops it, for `kept`.
fn dropped(test: &str, target: &str, kept: &str) -> (String, String) {
    let reason = format!(
        "{test} is placed in the target {target} of crate kestrike, whose build drops it: \
         the `unit_test!` in scope hands the test to the target {kept}"
    );
    ("nonexistent-test".to_owned(), reason)
}

/// The refusal of a unit test placed in `target` where the selector's check reports
/// `problem` for the `unit_test!` definitions that decide for it.
fn unproved(test: &str, target: &str, problem: &str) -> (String, String) {
    let reason = format!(
        "{test} is placed in the target {target} of crate kestrike, and no target is proved \
         to keep it, since the selector's check does not read the `unit_test!` definitions \
         that decide for it: {problem}"
    );
    ("nonexistent-test".to_owned(), reason)
}

/// The keeper reads a root as the compiler does, without its interpreter line. A comment that the
/// line opens hides no import of the unit-test attribute below it, so a test placed in the target
/// that drops it is refused, and the same test is admitted in the target that keeps it. The import's
/// text on the line alone brings no attribute in: a test of such a root is a test of its own target.
#[test]
fn an_interpreter_line_hides_no_unit_test_attribute_of_a_root_and_brings_none_in() {
    let moved = "net::moved_tests::moved";
    let mut sources = split_sources("library_unit_test");
    for (name, text) in &mut sources {
        match *name {
            "crates/kestrike/src/lib.rs" | "crates/kestrike/src/net_unit.rs" => {
                *text = format!("#!/bin/tool /*\n{text}// */\n");
            }
            "crates/kestrike/tests/cli.rs" => {
                *text = format!("#!/bin/tool extern crate unit_test_attribute;\n{text}");
            }
            _ => {}
        }
    }
    let judged =
        |library: &[&str], target, unit: &[&str]| split_judged(&sources, library, (target, unit));
    let refused = [dropped(moved, "kestrike", "net_unit")];
    assert_eq!(judged(&[moved], "net_unit", &[]), refused);
    assert_eq!(judged(&[], "net_unit", &[moved]), []);
    assert_eq!(judged(&[], "cli", &["words::t"]), []);
}

/// The census reads a witness where the admission admits its citation: a unit test placed in the
/// target whose build keeps it gives its text, and one placed in a target whose build drops it gives
/// none, though the function stands in the text of that target's root as well.
#[test]
fn a_witness_that_its_target_s_build_drops_has_no_text() {
    let top = Scratch::new("catalog-dropped-witness");
    for (name, text) in split_sources("library_unit_test") {
        let path = top.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let quint = listing(&top, "[]");
    let declaration = QuintDeclaration::new(&top.0);
    let mut judge = Catalog::new(&top.0, &quint, &declaration, &Value::Null, &[], &[]);
    let (krate, moved) = (
        Text::from("kestrike"),
        Text::from("net::moved_tests::moved"),
    );
    let mut read = |target: &str| {
        let target = &Text::from(target);
        let place = Resolved::Target(Place {
            krate: &krate,
            target,
        });
        judge.cited_text(&moved, "workspace", place, None).unwrap()
    };
    assert_eq!(read("net_unit"), "#[test]\nfn moved() {}");
    assert_eq!(read("kestrike"), "");
}

/// A root that brings in the unit-test attribute hands each test function to the
/// `unit_test!` in scope, which hands it to one root macro, and a target whose root expands
/// that macro to nothing drops it: the function stands in the text of each such root, and
/// each test of this case is a test of one target. The admission takes the keeping target
/// from the routing
/// that the selector's check reads. `net/mod.rs` hands the tests below its `unit_test!` to
/// `net_unit`, and a module that defines its own, as `client` does, or that stands above
/// it, keeps its tests in the library. A citation placed in the target that keeps its test
/// is admitted, and one placed in the other is refused with both targets, in each
/// direction. Where a keeper's `unit_test!` stands in a form the check does not read, no
/// target is proved to keep a test of `net`, and a test outside `net` is admitted; where a
/// file outside the trees defines a `unit_test!`, none is proved for any test. The one
/// `unit_test!` of the source root's `mod.rs` decides for a test outside the trees and for
/// a module of `net` above that tree's own: where it hands its tests to another macro than
/// the library's, or the file defines none, or the `mod` line of `net` stands under
/// `macro_use`, which carries that tree's definition over the modules declared below it,
/// no target is proved to keep either. A test of a
/// root that brings in no unit-test attribute is a standard test of its own target, and a
/// root of another crate that brings the attribute in has no routing the check reads. A
/// record of a lane that runs the library is held to the library's tests the same way.
#[test]
fn a_unit_test_is_admitted_in_the_target_whose_build_keeps_it_alone() {
    let (moved, kept) = ("net::moved_tests::moved", "net::client::kept");
    let (above, plain) = ("net::above_tests::kept_above", "plain::t");
    let read = split_sources("library_unit_test");
    let judged = |library: &[&str], unit: &[&str]| split_judged(&read, library, ("net_unit", unit));
    assert_eq!(judged(&[kept, above, plain], &[moved]), []);
    assert_eq!(split_judged(&read, &[kept], ("cli", &["words::t"])), []);
    assert_eq!(
        judged(&[kept, moved], &[]),
        [dropped(moved, "kestrike", "net_unit")]
    );
    assert_eq!(
        judged(&[kept], &[moved, plain]),
        [dropped(plain, "net_unit", "kestrike")]
    );
    assert_eq!(
        judged(&[plain], &[moved, kept]),
        [dropped(kept, "net_unit", "kestrike")]
    );
    assert_eq!(
        judged(&[plain], &[moved, above]),
        [dropped(above, "net_unit", "kestrike")]
    );
    let sources: Vec<(&str, &str)> = read.iter().map(|(name, text)| (*name, &**text)).collect();
    let inventory = split_inventory(&[kept], ("net_unit", &[moved]), &[kept, moved]);
    let lane = record("m", "miri", &format!("{:?}", [kept, moved]), "[]", "r");
    let found = judged_in(&sources, &inventory, &[lane]);
    assert_eq!(
        of_record(&found, "m"),
        [dropped(moved, "kestrike", "net_unit")]
    );
    let unread = split_sources("other_unit_test");
    let found = split_judged(&unread, &[kept, plain], ("net_unit", &[moved]));
    let handed = "the unit_test! of crates/kestrike/src/net/client.rs hands its tests to \
                  another macro than library_unit_test!";
    let expected = [
        unproved(kept, "kestrike", handed),
        unproved(moved, "net_unit", handed),
    ];
    assert_eq!(found, expected);
    let mut beside = split_sources("library_unit_test");
    let keeper = "macro_rules! unit_test {\n    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };\n}\n";
    beside.push(("crates/kestrike/src/other.rs", keeper.to_owned()));
    let found = split_judged(&beside, &[kept, plain], ("net_unit", &[moved]));
    let defined = "crates/kestrike/src/other.rs defines a unit_test! outside failover, host, \
                   net and storage, the trees whose keepers this check reads";
    let expected = [
        unproved(kept, "kestrike", defined),
        unproved(plain, "kestrike", defined),
        unproved(moved, "net_unit", defined),
    ];
    assert_eq!(found, expected);
    let root = "crates/kestrike/src/mod.rs";
    let rooted = |text: String| {
        let mut sources = split_sources("library_unit_test");
        sources.retain(|(name, _)| *name != root);
        sources.push((root, text));
        sources
    };
    let handing = "#[cfg(test)]\nmacro_rules! unit_test {\n    ($($test:tt)*) => { $crate::net_unit_test! { $($test)* } };\n}\n";
    let elsewhere = rooted(format!("{handing}\n{SPLIT_MODULES}"));
    let found = split_judged(&elsewhere, &[above, plain], ("net_unit", &[]));
    let handed = "the unit_test! of crates/kestrike/src/mod.rs hands its tests to another \
                  macro than library_unit_test!";
    let expected = [
        unproved(above, "kestrike", handed),
        unproved(plain, "kestrike", handed),
    ];
    assert_eq!(found, expected);
    let undefined = rooted(SPLIT_MODULES.to_owned());
    let found = split_judged(&undefined, &[above, plain], ("net_unit", &[]));
    let none = "crates/kestrike/src/mod.rs defines no unit_test! of the modules declared \
                below it";
    let expected = [
        unproved(above, "kestrike", none),
        unproved(plain, "kestrike", none),
    ];
    assert_eq!(found, expected);
    let defined = &read.iter().find(|(name, _)| *name == root).unwrap().1;
    let carried = rooted(defined.replace("pub mod net;", "#[macro_use]\npub mod net;"));
    let found = split_judged(&carried, &[above, plain], ("net_unit", &[]));
    let shadowed = "crates/kestrike/src/mod.rs declares the module net under macro_use, which \
                    carries a unit_test! the module defines over the modules declared below it";
    let expected = [
        unproved(above, "kestrike", shadowed),
        unproved(plain, "kestrike", shadowed),
    ];
    assert_eq!(found, expected);
    let foreign = [
        ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
        (
            "crates/k/src/lib.rs",
            "mod m {\n    #[test]\n    fn t() {}\n}\n#[macro_use]\nextern crate unit_test_attribute;\n",
        ),
    ];
    let inventory = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
        "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}}}}"#;
    let inventory = json::parse(inventory).unwrap();
    let found = judged_in(&foreign, &inventory, &[cites("a", &["m::t"], &[])]);
    let outside = "m::t is placed in the target k of crate k, and no target is proved to keep \
                   it, since the selector's check does not read the `unit_test!` definitions \
                   that decide for it: crates/k/src/lib.rs brings in the unit-test attribute \
                   outside crates/kestrike/src, the one tree whose unit_test! definitions this \
                   check reads";
    let expected = [("nonexistent-test".to_owned(), outside.to_owned())];
    assert_eq!(of_record(&found, "a"), expected);
}

/// The files of `from` and of the directories below it, copied to `to`.
fn copied(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copied(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// A module of `storage` that defines its own `unit_test!` hands its tests back to the
/// library, where `storage/mod.rs` hands the tests of every other module of the tree to
/// `storage_unit`. The selector's check holds the tree to its list of such keepers file by
/// file, so the case reads a copy of the checkout's own `storage` below roots of its own,
/// with one test planted in the keeper `publication_tests` and one in `hit_tests`. Each is
/// admitted in the target that keeps it and refused in the other, with both targets. A
/// file of commands in a tree of `cell_unit` hands its tests to a root macro that the
/// library's root and `cell_unit`'s both keep: a test planted there is admitted in each of
/// the two and refused in `storage_unit`, which drops it, with both, where a test of that
/// tree's `commands_tests` is `cell_unit`'s alone. A `unit_test!` in a file outside the
/// trees, which a tree can mount by a path, and a keeper that hands its tests elsewhere
/// than the tree's list says, each leave no test of `storage` with a proved target. So does
/// a file beside the trees of `cell_unit` that names one of that target's root macros: the
/// check's reader of a root macro's name, inside the forms of `storage`, refuses that plant,
/// and `select-tests check` holds the rule on the roots laid later by itself. And
/// a tree of `cell_unit` whose `mod` line stands under an attribute the check does not
/// read leaves no test of that tree with one.
#[test]
fn a_test_of_a_storage_keeper_is_the_library_s_and_its_neighbour_storage_unit_s() {
    let top = Scratch::new("catalog-split-storage");
    let source = top.0.join("crates/kestrike/src");
    let storage = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike/src/storage");
    copied(&storage, &source.join("storage"));
    let table = |name: &str| format!("\n[[test]]\nname = \"{name}\"\npath = \"src/{name}.rs\"\n");
    let manifest = format!(
        "[package]\nname = \"kestrike\"\n{}{}",
        table("storage_unit"),
        table("cell_unit")
    );
    fs::write(top.0.join("crates/kestrike/Cargo.toml"), manifest).unwrap();
    for root in ["lib.rs", "storage_unit.rs", "cell_unit.rs"] {
        fs::write(source.join(root), SPLIT_ROOT).unwrap();
    }
    let definition = "macro_rules! unit_test {\n    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };\n}\n";
    let root = format!("#[cfg(test)]\n{definition}\npub mod storage;\n");
    fs::write(source.join("mod.rs"), root).unwrap();
    let commands = "device/spdk/hardware_tests/cell/commands.rs";
    let beside = "device/spdk/hardware_tests/cell/commands_tests.rs";
    for file in ["publication_tests.rs", "hit_tests.rs", commands, beside] {
        let path = source.join("storage").join(file);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(
            path,
            format!("{text}\n#[test]\nfn planted_by_the_case() {{}}\n"),
        )
        .unwrap();
    }
    let kept = "storage::publication_tests::planted_by_the_case";
    let moved = "storage::hit_tests::planted_by_the_case";
    let command = "storage::device::spdk::hardware_tests::cell::commands::planted_by_the_case";
    let cell = "storage::device::spdk::hardware_tests::cell::commands_tests::planted_by_the_case";
    let judged = |library: &[&str], target: &str, unit: &[&str]| {
        let inventory = split_inventory(library, (target, unit), &[]);
        let records = [cites("a", &[library, unit].concat(), &[])];
        of_record(&judging_at(&top, &inventory, &records).unwrap(), "a")
    };
    assert_eq!(judged(&[kept, command], "storage_unit", &[moved]), []);
    assert_eq!(
        judged(&[kept, moved], "storage_unit", &[]),
        [dropped(moved, "kestrike", "storage_unit")]
    );
    assert_eq!(
        judged(&[], "storage_unit", &[kept, moved]),
        [dropped(kept, "storage_unit", "kestrike")]
    );
    assert_eq!(judged(&[kept], "cell_unit", &[command, cell]), []);
    assert_eq!(
        judged(&[kept, cell], "storage_unit", &[command]),
        [
            dropped(cell, "kestrike", "cell_unit"),
            dropped(command, "storage_unit", "kestrike and cell_unit")
        ]
    );
    let outside = source.join("other.rs");
    fs::write(&outside, definition).unwrap();
    let defined = "crates/kestrike/src/other.rs defines a unit_test! outside failover, host, \
                   net and storage, the trees whose keepers this check reads";
    let expected = [
        unproved(kept, "kestrike", defined),
        unproved(moved, "storage_unit", defined),
    ];
    assert_eq!(judged(&[kept], "storage_unit", &[moved]), expected);
    fs::remove_file(&outside).unwrap();
    let tests = "storage/device/spdk/hardware_tests";
    let parent = source.join(format!("{tests}.rs"));
    let lines = fs::read_to_string(&parent).unwrap();
    let gated = lines.replace("\nmod cell;\n", "\n#[cfg(all(test))]\nmod cell;\n");
    assert_ne!(gated, lines);
    fs::write(&parent, gated).unwrap();
    let mounted = "the tree crates/kestrike/src/storage/device/spdk/hardware_tests/cell/mod.rs \
                   has no mount this check reads: \
                   crates/kestrike/src/storage/device/spdk/hardware_tests.rs declares the \
                   keeper cell under attributes outside the forms this check reads";
    assert_eq!(
        judged(&[], "cell_unit", &[cell]),
        [unproved(cell, "cell_unit", mounted)]
    );
    fs::write(&parent, lines).unwrap();
    let beside_trees = source.join(format!("{tests}/io2_journal/mod.rs"));
    let journal = fs::read_to_string(&beside_trees).unwrap();
    fs::write(&beside_trees, format!("{journal}\ncell_unit_test! {{}}\n")).unwrap();
    let named = "crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/mod.rs \
                 holds a name that ends in _unit_test, as each root macro's does, other than \
                 through $crate, or names unit_test! other than to define or call it: a test \
                 handed on by such a name can go to another target than the one of the \
                 unit_test! in scope";
    let expected = [
        unproved(kept, "kestrike", named),
        unproved(moved, "storage_unit", named),
    ];
    assert_eq!(judged(&[kept], "storage_unit", &[moved]), expected);
    fs::write(&beside_trees, journal).unwrap();
    let keeper = source.join("storage/publication_tests.rs");
    let text = fs::read_to_string(&keeper).unwrap();
    fs::write(
        &keeper,
        text.replace("library_unit_test", "other_unit_test"),
    )
    .unwrap();
    let handed = "the unit_test! of crates/kestrike/src/storage/publication_tests.rs hands its \
                  tests to another macro than library_unit_test!";
    let expected = [
        unproved(kept, "kestrike", handed),
        unproved(moved, "storage_unit", handed),
    ];
    assert_eq!(judged(&[kept], "storage_unit", &[moved]), expected);
}

/// A keeper of a tree below a wrapped declaration: `storage/mod.rs` wraps the declaration of
/// a module that mounts the keeper `publication_tests.rs` a second time, and a unit target
/// that keeps the keeper's tests drops the wrap with the module. The selector's check
/// reports it beside the forms of the tree's own `unit_test!` definitions, which stay as
/// they were, so an admission that read those forms alone would admit both tests.
#[test]
fn a_test_of_a_tree_whose_keeper_stands_below_a_wrapped_declaration_is_unproved() {
    let top = Scratch::new("catalog-wrapped-keeper");
    let source = top.0.join("crates/kestrike/src");
    let storage = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrike/src/storage");
    copied(&storage, &source.join("storage"));
    let manifest = "[package]\nname = \"kestrike\"\nedition = \"2024\"\n\n[[test]]\nname = \"storage_unit\"\n\
                    path = \"src/storage_unit.rs\"\n";
    fs::write(top.0.join("crates/kestrike/Cargo.toml"), manifest).unwrap();
    for root in ["lib.rs", "storage_unit.rs"] {
        fs::write(source.join(root), SPLIT_ROOT).unwrap();
    }
    // The crate's root as the check holds it: the one definition of the wrap's macro, and the
    // `unit_test!` of the modules below.
    let wrap = "#[cfg(test)]\nmacro_rules! test_module {\n    ($visibility:vis mod $name:ident;) => {\n        \
                unit_test! { #[cfg(any())] fn dropped() {} $visibility mod $name; }\n    };\n}\n";
    let definition = "#[cfg(test)]\nmacro_rules! unit_test {\n    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };\n}\n";
    fs::write(
        source.join("mod.rs"),
        format!("{wrap}{definition}\npub mod storage;\n"),
    )
    .unwrap();
    for file in ["publication_tests.rs", "hit_tests.rs"] {
        let path = source.join("storage").join(file);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(
            path,
            format!("{text}\n#[test]\nfn planted_by_the_case() {{}}\n"),
        )
        .unwrap();
    }
    let kept = "storage::publication_tests::planted_by_the_case";
    let moved = "storage::hit_tests::planted_by_the_case";
    let judged = || {
        let inventory = split_inventory(&[kept], ("storage_unit", &[moved]), &[]);
        let records = [cites("a", &[kept, moved], &[])];
        of_record(&judging_at(&top, &inventory, &records).unwrap(), "a")
    };
    assert_eq!(judged(), []);
    let again = "#[path = \"publication_tests.rs\"]\nmod twin;\n";
    fs::write(source.join("storage/again.rs"), again).unwrap();
    let tree = source.join("storage/mod.rs");
    let lines = fs::read_to_string(&tree).unwrap();
    let wrapped = format!("{lines}\n#[cfg(test)]\ntest_module! {{ mod again; }}\n");
    fs::write(&tree, wrapped).unwrap();
    let below = "crates/kestrike/src/storage/mod.rs declares the keeper again inside a call that \
                 hands it to the unit_test! in scope there, so a unit target that keeps tests \
                 of the keeper drops the module";
    let expected = [
        unproved(kept, "kestrike", below),
        unproved(moved, "storage_unit", below),
    ];
    assert_eq!(judged(), expected);
}

/// The inventory of [`ASSERTING_SOURCES`]: the library of `k` holds the `workspace` job, and
/// the `loom` module `model` names it.
const ASSERTING: &str = r#"{"baseline": "b1",
  "loom": {"model": {"target": "k", "ignored": [], "tests": ["m::checked", "m::unchecked"]}},
  "qualified": {},
  "ordinary": {"k": {"targets": ["k"], "ignored": {},
                     "required": {"k": {"catalog": "workspace",
                                        "tests": ["m::checked", "m::unchecked"]}}}}}"#;

/// A library with a test under `debug_assertions` and a test under its negation.
const ASSERTING_SOURCES: [(&str, &str); 2] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        concat!(
            "mod m {\n    #[cfg(debug_assertions)]\n    #[test]\n    fn checked() {}\n\n",
            "    #[cfg(not(debug_assertions))]\n    #[test]\n    fn unchecked() {}\n}\n",
        ),
    ),
];

/// A lane's build holds `debug_assertions` by its profile's default: set in the workspace
/// lane's dev build, and unset in the `loom` lane's release build. A profile of the
/// checkout's root manifest that writes a `debug-assertions` member can give a build
/// another value, which the reader does not model: the option is then undecided for every
/// build, and a test behind it or behind its negation is refused as one that no build is
/// shown to hold. A root manifest whose profiles write no such member, and a checkout
/// with none, leave the defaults, under which each lane holds one of the two tests.
#[test]
fn a_profile_that_writes_debug_assertions_leaves_the_option_undecided_for_every_build() {
    let by = |root: Option<&str>, job: &str, test: &str| {
        let mut sources = ASSERTING_SOURCES.to_vec();
        sources.extend(root.map(|root| ("Cargo.toml", root)));
        let library = lane_library(&json::parse(ASSERTING).unwrap());
        commanded(ASSERTING, &sources, &[], (job, &[test], &[]), &library)
    };
    let untested = |found: &Result<Vec<(String, String)>, Fault>, test: &str| {
        let place = format!("{test} is no #[test] fn under its module path");
        matches!(found.as_deref(), Ok([(code, reason)])
            if code == "nonexistent-test" && reason.starts_with(&place))
    };
    let plain = "[workspace]\nmembers = [\"crates/*\"]\n\n[profile.release]\nlto = true\n";
    for root in [None, Some(plain)] {
        assert_eq!(by(root, "workspace", "m::checked"), Ok(Vec::new()));
        assert_eq!(by(root, "loom", "m::unchecked"), Ok(Vec::new()));
        let found = by(root, "workspace", "m::unchecked");
        assert!(untested(&found, "m::unchecked"), "{found:?}");
        let found = by(root, "loom", "m::checked");
        assert!(untested(&found, "m::checked"), "{found:?}");
    }
    let written = [
        "[profile.release]\ndebug-assertions = true\n",
        "[profile.dev]\ndebug-assertions = false\n",
        "[profile.ci]\ninherits = \"dev\"\ndebug-assertions = false\n",
        "[profile.dev.package.k]\ndebug-assertions = false\n",
    ];
    for root in written {
        for job in ["workspace", "loom"] {
            for test in ["m::checked", "m::unchecked"] {
                let found = by(Some(root), job, test);
                assert!(untested(&found, test), "{root:?}: {job} {test}: {found:?}");
            }
        }
    }
    // A root manifest that stands and is no TOML document ends the judgment with its path.
    let found = by(Some("[profile\n"), "workspace", "m::checked");
    let named = found.as_ref().map_err(|fault| {
        fault.class() == "ValueError" && fault.to_string().contains("/Cargo.toml: ")
    });
    assert_eq!(named.err(), Some(true), "{found:?}");
}

/// The inventory of [`VERSIONED_SOURCES`]: the integration target `versioned` of the crate
/// `far`.
const VERSIONED: &str = r#"{"baseline": "b1", "loom": {}, "qualified": {}, "ordinary": {
  "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
  "far": {"required": {"versioned": {"tests": ["gated", "plain", "pathed", "within::t"]}},
          "ignored": {}}}}"#;

/// An integration target with a test behind an attribute of `rustversion`, a plain test, a
/// test behind such an attribute whose path opens at the root, and a test in a module
/// behind one.
const VERSIONED_SOURCES: [(&str, &str); 4] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n}\n",
    ),
    ("crates/far/Cargo.toml", "[package]\nname = \"far\"\n"),
    (
        "crates/far/tests/versioned.rs",
        concat!(
            "#[rustversion::nightly]\n#[test]\nfn gated() {}\n\n",
            "#[test]\nfn plain() {}\n\n",
            "#[::rustversion::since(1.90)]\n#[test]\nfn pathed() {}\n\n",
            "#[rustversion::stable]\nmod within {\n    #[test]\n    fn t() {}\n}\n",
        ),
    ),
];

/// An attribute of `rustversion` keeps or removes its item by the compiler's version, which
/// the tables of no build hold. A run of attributes with a direct attribute whose path
/// opens with `rustversion` is undecided: a function behind it is refused as one that no
/// build is shown to hold, and a module on the way behind it ends the judgment. A plain
/// `#[test]` beside them counts.
#[test]
fn a_test_behind_an_attribute_of_rustversion_is_undecided_and_a_plain_test_counts() {
    let inventory = json::parse(VERSIONED).unwrap();
    let records = [cites("a", &["m::t", "plain"], &[])];
    let found = judged_in(&VERSIONED_SOURCES, &inventory, &records);
    assert_eq!(of_record(&found, "a"), []);
    // A function behind an undecided run is one that no build is shown to hold.
    for test in ["gated", "pathed"] {
        let records = [cites("a", &[test], &[])];
        let found = judged_in(&VERSIONED_SOURCES, &inventory, &records);
        let place = "is no #[test] fn under its module path in the target versioned of the \
                     far sources";
        let untested = ("nonexistent-test".to_owned(), format!("{test} {place}"));
        assert_eq!(of_record(&found, "a"), [untested], "{test}");
    }
    // A module on the way behind one ends the judgment with the file and the run.
    let records = [cites("a", &["within::t"], &[])];
    let fault = judging(&VERSIONED_SOURCES, &inventory, &records).unwrap_err();
    let words = fault.to_string();
    assert!(words.contains("crates/far/tests/versioned.rs"), "{words}");
    let undecided = "a condition the reader cannot weigh: #[rustversion::stable]";
    assert!(words.contains(undecided), "{words}");
}

/// The inventory of [`IGNORING_SOURCES`]: the integration target `ignoring` of the crate
/// `far`, whose tests the `workspace` job's holder and the qualified lane `nightly` cite.
/// It declares one ignore, of the test `declared`. The lane's command selects no ignored
/// test as the entry stands.
const IGNORING: &str = r#"{"baseline": "b1", "loom": {},
  "qualified": {
    "nightly": {"crate": "far", "target": "ignoring", "ignored": false,
                "rows": [{"tests": ["skipped", "plain", "declared"]}]}},
  "ordinary": {
    "k": {"required": {"k": {"catalog": "workspace", "tests": ["m::t"]}}, "ignored": {}},
    "far": {"required": {"ignoring": {"tests": ["skipped", "reasoned", "plain", "off_miri",
                                                "on_windows", "featured", "noted",
                                                "declared"]}},
            "ignored": {"ignoring": ["declared"]}}}}"#;

/// An integration target with a test behind a direct `ignore`, one behind an `ignore` with
/// a reason, a plain test, a test that a `cfg_attr` ignores outside Miri and one that it
/// ignores on Windows, a test that a `cfg_attr` ignores under a feature, and a test whose
/// comment and doc text alone spell the attribute.
const IGNORING_SOURCES: [(&str, &str); 4] = [
    ("crates/k/Cargo.toml", "[package]\nname = \"k\"\n"),
    (
        "crates/k/src/lib.rs",
        "mod m {\n    #[test]\n    fn t() {\n        assert!(true)\n    }\n}\n",
    ),
    ("crates/far/Cargo.toml", "[package]\nname = \"far\"\n"),
    (
        "crates/far/tests/ignoring.rs",
        concat!(
            "#[test]\n#[ignore]\nfn skipped() {}\n\n",
            "#[ignore = \"slow\"]\n#[test]\nfn reasoned() {}\n\n",
            "#[test]\nfn plain() {}\n\n",
            "#[test]\n#[cfg_attr(not(miri), ignore)]\nfn off_miri() {}\n\n",
            "#[test]\n#[cfg_attr(windows, ignore = \"slow there\")]\nfn on_windows() {}\n\n",
            "#[test]\n#[cfg_attr(feature = \"slow\", ignore)]\nfn featured() {}\n\n",
            "// #[ignore]\n#[doc = \"#[ignore]\"]\n#[test]\nfn noted() {}\n\n",
            "#[test]\n#[ignore]\nfn declared() {}\n",
        ),
    ),
];

/// A lane whose command selects no ignored test does not run a test that its source
/// ignores. Where no registry declares the ignore, a citation of a test behind a direct
/// `ignore`, with a reason or without, is refused, and so is one behind a `cfg_attr` that
/// applies `ignore` under a predicate that holds in the build of the citing lane. A
/// predicate that the build's tables leave undecided refuses the citation too. A predicate
/// that fails in that build ignores nothing, and neither does the attribute's text in a
/// comment or a literal. A qualified lane whose entry says that its selection stands
/// among the ignored tests runs them, and its citation of such a test is admitted. An
/// ignore that the inventory declares is judged as before: refused as a declared ignore
/// for the `workspace` job, and admitted for a lane whose entry selects the test itself.
#[test]
fn a_cited_test_that_its_source_ignores_is_refused_unless_its_lane_selects_ignored_tests() {
    let inventory = json::parse(IGNORING).unwrap();
    let cited = |tests: &[&str]| {
        let records = [cites("a", tests, &[])];
        of_record(&judged_in(&IGNORING_SOURCES, &inventory, &records), "a")
    };
    assert_eq!(cited(&["m::t", "plain", "on_windows", "noted"]), []);
    let ignored = |test: &str| {
        let words = "carries an ignore in its source that no registry declares, and the \
                     command of its lane runs no ignored test";
        (
            "ignored-required-test".to_owned(),
            format!("{test} {words}"),
        )
    };
    for test in ["skipped", "reasoned", "off_miri"] {
        assert_eq!(cited(&[test]), [ignored(test)], "{test}");
    }
    let undecided = "featured carries an ignore in its source under a condition that the \
                     reader cannot weigh for the build of its lane";
    let expected = [("ignored-required-test".to_owned(), undecided.to_owned())];
    assert_eq!(cited(&["featured"]), expected);

    let by_lane = |inventory: &str, test: &str| {
        let cited = ("nightly", &[test][..], &[][..]);
        let found = of_the_record(inventory, &IGNORING_SOURCES, &["nightly"], cited, "k");
        // The fixture's workflow places the lane's job outside the gate's needs.
        found.map(|mut found| {
            found.retain(|(code, _)| code != "gate-structure");
            found
        })
    };
    assert_eq!(by_lane(IGNORING, "plain"), Ok(Vec::new()));
    assert_eq!(by_lane(IGNORING, "skipped"), Ok(vec![ignored("skipped")]));
    let selecting = IGNORING.replace("\"ignored\": false", "\"ignored\": true");
    assert_ne!(selecting, IGNORING);
    assert_eq!(by_lane(&selecting, "skipped"), Ok(Vec::new()));
    // The declared ignore keeps today's answers in both lanes.
    let declared = (
        "ignored-required-test".to_owned(),
        "declared is a declared ignore".to_owned(),
    );
    assert_eq!(cited(&["declared"]), [declared]);
    assert_eq!(by_lane(IGNORING, "declared"), Ok(Vec::new()));
}

/// A lookup of a job with no runner asks no runner. Beside a runner whose listing cannot
/// be read, a fresh judge, which has listed nothing, answers a lookup of each such job
/// with no outcome and no fault, and the `tlc` job's from its own cases: the listing's
/// crash is the `quint` job's alone.
#[test]
fn a_lookup_of_a_job_with_no_runner_reads_no_runner_s_input() {
    let top = Scratch::new("catalog-quint-unlisted");
    let quint = listing(&top, "no listing");
    let inventory = json::parse(INVENTORY).unwrap();
    let declaration = QuintDeclaration::new(&top.0);
    let test = Text::from("m::t");
    let unrun = [
        "workspace",
        "miri",
        "sweep",
        "loom",
        "asan",
        "qemu",
        "kani",
        "nightly",
        "",
    ];
    for job in unrun {
        let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
        assert_eq!(judge.runner_text(&test, job), Ok(None), "{job}");
    }
    let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
    assert_eq!(judge.runner_text(&test, "tlc"), Ok(Some(Text::default())));
    let mut judge = Catalog::new(&top.0, &quint, &declaration, &inventory, &[], &[]);
    let fault = judge.runner_text(&test, "quint").unwrap_err();
    assert_eq!(fault.class(), "Crash", "{fault}");
}

/// A cited case of a checker's job is one that the checker's declaration lists. A record
/// of the `tlc` job that cites a case of its profile and a name that the profile lacks is
/// refused for the second as for a test outside the inventory, and the declared case
/// beside it draws no refusal. The fixture's workflow holds no job `tlc`, so the record
/// draws that refusal as well.
#[test]
fn a_cited_case_that_its_checker_s_declaration_lacks_is_refused() {
    let declared = (
        "verification/tlc/expected.json",
        r#"{"profiles": {"pr": ["NoConflict"]}}"#,
    );
    let control = r#"[{"test": "NoConflict", "violation": "Invariant NoConflict is violated"}]"#;
    let record = record("a", "tlc", r#"["NoConflict", "Undeclared"]"#, control, "r")
        .replace(r#""job": "tlc""#, r#""job": "tlc", "module": "pr""#);
    let catalog = format!(r#"{{"baseline": "b1", "records": [{record}]}}"#);
    let refused = of_record_a(judged_with(INVENTORY, SOURCE, Some(declared), &catalog));
    assert_eq!(
        refused,
        [
            "missing-job: job 'tlc' is not a workflow job",
            "nonexistent-test: Undeclared is not in the inventory for job tlc",
        ]
    );
}
