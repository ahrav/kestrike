use std::fmt::Debug;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{ARGV_BOUND, EXIT_BOUND, compare, compared_runs, exported};
use crate::genmc::case::tests::{in_time, socket_at};
use crate::genmc::refusal::{Code, Error};
use crate::json::{Value, parse};
use crate::kani::declaration::declaration_with_unlisted;
use crate::kani::evidence::READ_BOUND;
use crate::kani::{EXPECTED, INVENTORY, VERUS};
use crate::paths::tests::Scratch;
use crate::red_green::evidence::tests::mkfifo;
use crate::restart::{rerun, started_again};

const DECLARATION: &str = r#"{"kani": "0.68.0", "package": "kestrike",
 "cbmc": ["--max-field-sensitivity-array-size", "128"], "batch_budget": {"pr": 2, "scheduled": 2},
 "weights": {}, "sources": ["crates/kestrike/src/a.rs"], "singles": {"m::a": 1, "m::b": 1, "m::c": 1},
 "families": {}, "unreachable": {}, "compared": ["m::a", "m::b"], "argument_only": {},
 "pr": ["m::a"]}"#;

const CBMC: &str = "6.11.0 (cbmc-6.11.0)";

/// The name, status and checks of one harness of an export, each check as JSON text.
type Harness<'a> = (&'a str, &'a str, &'a [String]);

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

/// `line` is JSON text, so a case gives the line as a string, an integer or a float.
fn check(function: &str, category: &str, description: &str, status: &str, line: &str) -> String {
    format!(
        r#"{{"function": "{function}", "category": "{category}", "description": "{description}",
        "status": "{status}", "location": {{"file": "src/lib.rs", "line": {line}, "column": "5"}}}}"#
    )
}

fn base() -> Vec<String> {
    vec![
        check("f", "assertion", "the rule holds", "Success", r#""7""#),
        check("f", "assertion", "never reached", "Unreachable", r#""8""#),
        check(
            "g",
            "unwind",
            "unwinding assertion loop 0",
            "Success",
            r#""9""#,
        ),
        check(
            "f",
            "cover",
            "cover condition: seen",
            "Satisfied",
            r#""10""#,
        ),
    ]
}

fn export(kani: &str, cbmc: &str, runs: &[Harness]) -> String {
    let results: Vec<String> = runs
        .iter()
        .map(|(name, status, checks)| {
            format!(
                r#"{{"harness_id": "{name}", "status": "{status}", "checks": [{}]}}"#,
                checks.join(", ")
            )
        })
        .collect();
    format!(
        r#"{{"metadata": {{"kani_version": "{kani}"}}, "tools": {{"cbmc": "{cbmc}"}},
        "verification_results": {{"results": [{}]}}}}"#,
        results.join(", ")
    )
}

/// `top` and `evidence` are siblings in the scratch directory; `top` holds [`DECLARATION`] at
/// [`EXPECTED`].
struct Comparison {
    _scratch: Scratch,
    top: PathBuf,
    evidence: PathBuf,
}

impl Comparison {
    fn new() -> Self {
        let scratch = Scratch::new("kani-compare");
        let top = scratch.0.join("top");
        for (path, text) in [
            (EXPECTED, DECLARATION),
            (VERUS, r#"{"tests": {}}"#),
            (INVENTORY, r#"{"rows": []}"#),
        ] {
            let path = top.join(path);
            fs::create_dir_all(path.parent().expect("a declared file has a directory"))
                .expect("the declaration's directory is made");
            fs::write(path, text).expect("the declaration is written");
        }
        let evidence = scratch.0.join("evidence");
        fs::create_dir(&evidence).expect("the evidence directory is made");
        Self {
            _scratch: scratch,
            top,
            evidence,
        }
    }

    fn export_path(&self, arm: &str) -> String {
        format!("{}/compare-{arm}.json", self.evidence.display())
    }

    /// `argv` is the lane's recorded command of the run `arm` over `names`.
    fn argv(&self, names: &[&str], arm: &str) -> Vec<String> {
        let mut argv = words(&["cargo", "kani", "-p", "kestrike", "--lib", "--exact"]);
        for name in names {
            argv.extend(words(&["--harness", name]));
        }
        argv.extend(words(&[
            "-j",
            "2",
            "--output-format",
            "terse",
            "--target-dir",
            "target",
            "-Z",
            "unstable-options",
            "--export-json",
        ]));
        argv.push(self.export_path(arm));
        if arm == "with" {
            argv.extend(words(&[
                "--cbmc-args",
                "--max-field-sensitivity-array-size",
                "128",
            ]));
        }
        argv
    }

    fn arm(&self, arm: &str, argv: &[String], exit: &str, export: &str) {
        let file = |kind: &str| self.evidence.join(format!("compare-{arm}.{kind}"));
        fs::write(file("argv"), format!("{}\n", argv.join("\n"))).expect("the argv is written");
        fs::write(file("exit"), format!("{exit}\n")).expect("the exit is written");
        fs::write(file("json"), export).expect("the export is written");
    }

    fn record(&self, without: &[Harness], under: &[Harness]) {
        for (arm, runs) in [("without", without), ("with", under)] {
            let names: Vec<&str> = runs.iter().map(|(name, _, _)| *name).collect();
            let argv = self.argv(&names, arm);
            self.arm(arm, &argv, "0", &export("0.68.0", CBMC, runs));
        }
    }

    fn compared(&self) -> Result<(String, u8), Error> {
        compare(&self.top, &self.evidence)
    }
}

fn refused<T: Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Refusal(refusal)) if refusal.code() == Code::ToolFailure => {
            refusal.reason().to_owned()
        }
        other => panic!("the call is a tool failure, not {other:?}"),
    }
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(object) => object.get(key).expect("the report holds the member"),
        other => panic!("the report is an object, not {other:?}"),
    }
}

/// `lines` is empty where the report's `differing` has no entry for `name`.
fn lines(report: &str, name: &str) -> Vec<String> {
    let report = parse(report).expect("the report parses");
    match member(&report, "differing") {
        Value::Object(differing) => match differing.get(name) {
            None => Vec::new(),
            Some(Value::Array(lines)) => lines
                .iter()
                .map(|line| match line {
                    Value::String(line) => line.to_string(),
                    other => panic!("a differing line is a string, not {other:?}"),
                })
                .collect(),
            Some(other) => panic!("a harness's lines are a list, not {other:?}"),
        },
        other => panic!("differing is an object, not {other:?}"),
    }
}

fn one(without: &[String], under: &[String]) -> (String, u8) {
    let comparison = Comparison::new();
    comparison.record(
        &[("m::a", "Success", without)],
        &[("m::a", "Success", under)],
    );
    comparison.compared().expect("the comparison runs")
}

fn shown(function: &str, category: &str, description: &str, line: &str, status: &str) -> String {
    format!("('{function}', '{category}', '{description}', 'src/lib.rs', {line}, '5', '{status}')")
}

fn added(count: u64, first: &str) -> String {
    format!(
        "{count} checks under the arguments are absent or of another status without them, first \
         {first}"
    )
}

fn missing(count: u64, first: &str) -> String {
    format!(
        "{count} checks other than successful unwinding assertions are missing under the \
         arguments, first {first}"
    )
}

const COVERS: &str = "the covers or their statuses differ";

#[test]
fn a_dropped_successful_unwinding_assertion_alone_is_equal() {
    let comparison = Comparison::new();
    let all = base();
    let lacking = [&all[..2], &all[3..]].concat();
    comparison.record(
        &[("m::a", "Success", &all), ("m::b", "Success", &all)],
        &[("m::a", "Success", &all), ("m::b", "Success", &lacking)],
    );
    let (report, code) = comparison.compared().expect("the comparison runs");
    assert_eq!(code, 0, "{report}");
    assert_eq!(
        report,
        "{\n  \"checks\": 8,\n  \"differing\": {},\n  \"equal\": 2,\n  \"harnesses\": 2,\n  \
         \"unwinding_assertions_dropped\": {\n    \"m::b\": 1\n  }\n}\n"
    );
}

#[test]
fn each_planted_difference_is_a_mismatch_with_its_lines() {
    let all = base();
    let with = |at: usize, changed: String| {
        let mut checks = all.clone();
        checks[at] = changed;
        checks
    };
    let holds = |status, line| shown("f", "assertion", "the rule holds", line, status);
    let cover = |status| shown("f", "cover", "cover condition: seen", "'10'", status);
    let reached = |status| shown("f", "assertion", "never reached", "'8'", status);
    let new = check("f", "assertion", "a new check", "Success", r#""11""#);
    let planted: Vec<(Vec<String>, Vec<String>)> = vec![
        (
            [all.clone(), vec![new]].concat(),
            vec![added(
                1,
                &shown("f", "assertion", "a new check", "'11'", "Success"),
            )],
        ),
        (
            with(
                0,
                check("f", "assertion", "the rule holds", "Failure", r#""7""#),
            ),
            vec![
                added(1, &holds("Failure", "'7'")),
                missing(1, &holds("Success", "'7'")),
            ],
        ),
        (
            with(
                0,
                check("f", "assertion", "the rule holds", "Success", r#""70""#),
            ),
            vec![
                added(1, &holds("Success", "'70'")),
                missing(1, &holds("Success", "'7'")),
            ],
        ),
        (
            all[1..].to_vec(),
            vec![missing(1, &holds("Success", "'7'"))],
        ),
        (
            all[..3].to_vec(),
            vec![missing(1, &cover("Satisfied")), COVERS.to_owned()],
        ),
        (
            with(
                3,
                check(
                    "f",
                    "cover",
                    "cover condition: seen",
                    "Unsatisfiable",
                    r#""10""#,
                ),
            ),
            vec![
                added(1, &cover("Unsatisfiable")),
                missing(1, &cover("Satisfied")),
                COVERS.to_owned(),
            ],
        ),
        (
            with(
                1,
                check("f", "assertion", "never reached", "Success", r#""8""#),
            ),
            vec![
                added(1, &reached("Success")),
                missing(1, &reached("Unreachable")),
                "1 checks are unreachable without the arguments and 0 under them".to_owned(),
            ],
        ),
    ];
    for (under, expected) in planted {
        let (report, code) = one(&all, &under);
        assert_eq!((code, lines(&report, "m::a")), (1, expected), "{report}");
    }
}

#[test]
fn a_failed_run_or_a_dropped_unwinding_assertion_that_did_not_succeed_is_a_mismatch() {
    let all = base();
    let comparison = Comparison::new();
    comparison.record(&[("m::a", "Failure", &all)], &[("m::a", "Success", &all)]);
    let (report, code) = comparison.compared().expect("the comparison runs");
    assert_eq!(
        (code, lines(&report, "m::a")),
        (
            1,
            vec!["the runs end Failure without the arguments and Success under them".to_owned()]
        ),
        "{report}"
    );
    let lacking = [&all[..2], &all[3..]].concat();
    let unwind = |status| shown("g", "unwind", "unwinding assertion loop 0", "'9'", status);
    for (status, expected) in [
        ("Failure", vec![missing(1, &unwind("Failure"))]),
        (
            "Unreachable",
            vec![
                missing(1, &unwind("Unreachable")),
                "2 checks are unreachable without the arguments and 1 under them".to_owned(),
            ],
        ),
    ] {
        let mut without = all.clone();
        without[2] = check(
            "g",
            "unwind",
            "unwinding assertion loop 0",
            status,
            r#""9""#,
        );
        let (report, code) = one(&without, &lacking);
        assert_eq!((code, lines(&report, "m::a")), (1, expected), "{report}");
    }
}

#[test]
fn checks_whose_members_python_holds_equal_are_one_check() {
    let at = |line: &str| vec![check("f", "assertion", "the rule holds", "Success", line)];
    for (without, under) in [
        ("11", "11.0"),
        ("1", "true"),
        ("1.0", "true"),
        ("0", "-0.0"),
        ("false", "0.0"),
        ("9007199254740994", "9007199254740994.0"),
        ("1.5", "1.5"),
        ("null", "null"),
    ] {
        let (report, code) = one(&at(without), &at(under));
        let report_value = parse(&report).expect("the report parses");
        let dropped = member(&report_value, "unwinding_assertions_dropped");
        assert_eq!(
            (
                code,
                matches!(dropped, Value::Object(dropped) if dropped.is_empty())
            ),
            (0, true),
            "{without} against {under}: {report}"
        );
    }
    let holds = |line: &str| shown("f", "assertion", "the rule holds", line, "Success");
    for (without, under) in [
        ("9007199254740993", "9007199254740992.0"),
        (r#""11""#, "11"),
        ("1.5", "1.25"),
    ] {
        let (report, code) = one(&at(without), &at(under));
        let shown_without = without.replace('"', "'");
        assert_eq!(
            (code, lines(&report, "m::a")),
            (
                1,
                vec![added(1, &holds(under)), missing(1, &holds(&shown_without))]
            ),
            "{without} against {under}: {report}"
        );
    }
}

#[test]
fn the_lines_name_a_check_in_its_first_form() {
    let at = |line: &str| check("f", "assertion", "the rule holds", "Success", line);
    let holds = |line| shown("f", "assertion", "the rule holds", line, "Success");
    let (report, code) = one(&[at("11")], &[at("11.0"), at("11"), at("true")]);
    assert_eq!(
        (code, lines(&report, "m::a")),
        (1, vec![added(2, &holds("11.0"))]),
        "{report}"
    );
    let (report, code) = one(&[at("11.0"), at("11"), at("true")], &[at("true")]);
    assert_eq!(
        (code, lines(&report, "m::a")),
        (1, vec![missing(1, &holds("11.0"))]),
        "{report}"
    );
}

#[test]
fn a_missing_or_falsy_location_gives_three_null_members() {
    let bare =
        r#"{"function": "f", "category": "assertion", "description": "d", "status": "Success"}"#;
    let placed = |place: &str| {
        format!(
            r#"{{"function": "f", "category": "assertion", "description": "d", "status": "Success", "location": {place}}}"#
        )
    };
    for place in ["null", "[]", "{}", "0", r#""""#, r#"{"file": null}"#] {
        let (report, code) = one(&[bare.to_owned()], &[placed(place)]);
        assert_eq!(code, 0, "{place}: {report}");
    }
    let (report, code) = one(&[bare.to_owned()], &[placed(r#"{"line": 1}"#)]);
    assert_eq!(code, 1, "{report}");
}

#[test]
fn an_export_the_comparison_cannot_read_is_a_tool_failure() {
    let comparison = Comparison::new();
    let path = comparison.export_path("with");
    let lead = format!("{path} is no `cargo kani --export-json` file: ");
    let results = |results: &str| {
        format!(
            r#"{{"metadata": {{"kani_version": "0.68.0"}}, "tools": {{"cbmc": "{CBMC}"}},
            "verification_results": {{"results": [{results}]}}}}"#
        )
    };
    let harness = |checks: &str| {
        results(&format!(
            r#"{{"harness_id": "m::a", "status": "Success", "checks": [{checks}]}}"#
        ))
    };
    let shapeless = |description: &str, place: &str| {
        harness(&format!(
            r#"{{"function": "f", "category": "assertion", "description": {description},
            "status": "Success", "location": {place}}}"#
        ))
    };
    let refusals = [
        (
            r#"{"metadata": {}}"#.to_owned(),
            format!("{lead}KeyError('kani_version')"),
        ),
        (
            shapeless(r#"["d"]"#, "null"),
            format!("{lead}TypeError(\"unhashable type: 'list'\")"),
        ),
        (
            shapeless(r#""d""#, r#"{"line": {}}"#),
            format!("{lead}TypeError(\"unhashable type: 'dict'\")"),
        ),
        (
            shapeless(r#""d""#, "[1]"),
            format!("{lead}AttributeError(\"'list' object has no attribute 'get'\")"),
        ),
        (
            harness("5"),
            format!("{lead}AttributeError(\"'int' object has no attribute 'get'\")"),
        ),
        (
            results(r#"{"harness_id": "m::a", "checks": []}"#),
            format!("{lead}KeyError('status')"),
        ),
        (
            results(
                r#"{"harness_id": "m::a", "status": "Success", "checks": []},
                {"harness_id": "m::a", "checks": []}"#,
            ),
            format!("{path} reports m::a twice"),
        ),
        (
            export("0.69.0", CBMC, &[("m::a", "Success", &base())]),
            format!(
                "{path} is a run of Kani '0.69.0' with CBMC '{CBMC}'; the declaration compares \
                 under Kani 0.68.0 with CBMC 6.11.0"
            ),
        ),
        (
            export(
                "0.68.0",
                "6.12.0 (cbmc-6.12.0)",
                &[("m::a", "Success", &base())],
            ),
            format!(
                "{path} is a run of Kani '0.68.0' with CBMC '6.12.0 (cbmc-6.12.0)'; the \
                 declaration compares under Kani 0.68.0 with CBMC 6.11.0"
            ),
        ),
        (
            export("0.68.0", CBMC, &[("other::proof", "Success", &base())]),
            format!("{path} holds other::proof, where a comparison holds declared harnesses"),
        ),
        (
            export("0.68.0", CBMC, &[]),
            format!("{path} holds no harness, where a comparison holds declared harnesses"),
        ),
        (
            export("0.68.0", CBMC, &[("m::b", "Success", &base())]),
            "the exports hold other harnesses than the 1 the recorded runs name, ['m::b']"
                .to_owned(),
        ),
        (
            export(
                "0.68.0",
                CBMC,
                &[("m::a", "Success", &base()), ("m::b", "Success", &base())],
            ),
            "the exports hold other harnesses than the 1 the recorded runs name, ['m::b']"
                .to_owned(),
        ),
    ];
    let all = base();
    for (text, reason) in refusals {
        comparison.record(&[("m::a", "Success", &all)], &[("m::a", "Success", &all)]);
        fs::write(&path, &text).expect("the export is written");
        assert_eq!(refused(comparison.compared()), reason, "{text}");
    }
    comparison.record(&[("m::a", "Success", &all)], &[("m::a", "Success", &all)]);
    assert_eq!(comparison.compared().map(|(_, code)| code).ok(), Some(0));
}

#[test]
fn results_and_checks_held_in_an_object_or_a_string_iterate_as_python_iterates_them() {
    let comparison = Comparison::new();
    let path = comparison.export_path("with");
    let lead = format!("{path} is no `cargo kani --export-json` file: ");
    let exported = |results: &str| {
        format!(
            r#"{{"metadata": {{"kani_version": "0.68.0"}}, "tools": {{"cbmc": "{CBMC}"}},
            "verification_results": {{"results": {results}}}}}"#
        )
    };
    let harness = |checks: &str| {
        exported(&format!(
            r#"[{{"harness_id": "m::a", "status": "Success", "checks": {checks}}}]"#
        ))
    };
    let all = base();
    for checks in ["[]", "{}", r#""""#] {
        comparison.record(&[("m::a", "Success", &all)], &[("m::a", "Success", &all)]);
        for arm in ["without", "with"] {
            fs::write(comparison.export_path(arm), harness(checks)).expect("the export is written");
        }
        assert_eq!(
            comparison.compared().map(|(_, code)| code).ok(),
            Some(0),
            "{checks}"
        );
    }
    let unread = format!("{lead}AttributeError(\"'str' object has no attribute 'get'\")");
    for (text, reason) in [
        (harness(r#"{"k": 1}"#), unread.clone()),
        (harness(r#""k""#), unread),
        (
            exported("{}"),
            format!("{path} holds no harness, where a comparison holds declared harnesses"),
        ),
        (
            exported("5"),
            format!("{lead}TypeError(\"'int' object is not iterable\")"),
        ),
    ] {
        comparison.record(&[("m::a", "Success", &all)], &[("m::a", "Success", &all)]);
        fs::write(&path, &text).expect("the export is written");
        assert_eq!(refused(comparison.compared()), reason, "{text}");
    }
}

#[test]
fn an_array_member_in_both_exports_is_refused_at_the_first() {
    let comparison = Comparison::new();
    let listed = vec![check("f", "assertion", "d", "Success", "[7]")];
    comparison.record(
        &[("m::a", "Success", &listed)],
        &[("m::a", "Success", &listed)],
    );
    assert_eq!(
        refused(comparison.compared()),
        format!(
            "{} is no `cargo kani --export-json` file: TypeError(\"unhashable type: 'list'\")",
            comparison.export_path("without")
        )
    );
}

#[test]
fn a_declared_release_the_record_does_not_compare_is_a_key_error() {
    let comparison = Comparison::new();
    let all = base();
    comparison.record(&[("m::a", "Success", &all)], &[("m::a", "Success", &all)]);
    let mut expected = declaration_with_unlisted(&comparison.top).expect("the declaration loads");
    expected.kani = "0.69.0".to_owned();
    let path = PathBuf::from(comparison.export_path("with"));
    match exported(&path, &expected) {
        Err(Error::Key(key)) => assert_eq!(key, "'0.69.0'"),
        other => panic!("the release is a key error, not {other:?}"),
    }
}

#[test]
fn a_record_other_than_the_lanes_two_runs_is_a_tool_failure() {
    let comparison = Comparison::new();
    let all = base();
    let runs: &[Harness] = &[("m::a", "Success", &all)];
    let without = comparison.argv(&["m::a"], "without");
    let under = comparison.argv(&["m::a"], "with");
    let tail = 3;
    let unarmed = under[..under.len() - tail].to_vec();
    let swapped = |argv: &[String], from: &str, to: &str| -> Vec<String> {
        argv.iter()
            .map(|word| {
                if word == from {
                    to.to_owned()
                } else {
                    word.clone()
                }
            })
            .collect()
    };
    let mut doubled = unarmed.clone();
    doubled.pop();
    doubled.push(comparison.export_path("without"));
    doubled.extend(under[under.len() - tail..].iter().cloned());
    let mut larger = under.clone();
    larger.pop();
    larger.push("256".to_owned());
    let planted: Vec<(Vec<String>, Vec<String>, &str)> = vec![
        (without.clone(), unarmed.clone(), "compare-with.argv is "),
        (
            [without.clone(), under[under.len() - tail..].to_vec()].concat(),
            under.clone(),
            "compare-without.argv is ",
        ),
        (under.clone(), without.clone(), "compare-without.argv is "),
        (without.clone(), doubled, "compare-with.argv is "),
        (without.clone(), larger, "compare-with.argv is "),
        (
            without.clone(),
            [under.clone(), words(&["--no-assertions"])].concat(),
            "compare-with.argv is ",
        ),
        (
            without.clone(),
            swapped(&under, "--export-json", "--no-assertions"),
            "compare-with.argv is ",
        ),
        (
            swapped(&without, "unstable-options", "--verbose"),
            under.clone(),
            "compare-without.argv is ",
        ),
        (
            without.clone(),
            under
                .iter()
                .filter(|word| *word != "--exact")
                .cloned()
                .collect(),
            "compare-with.argv is ",
        ),
        (
            without
                .iter()
                .filter(|word| *word != "--lib")
                .cloned()
                .collect(),
            under.clone(),
            "compare-without.argv is ",
        ),
        (
            without.clone(),
            swapped(&under, "2", "1234567"),
            "compare-with.argv is ",
        ),
        (
            without.clone(),
            comparison.argv(&["m::b"], "with"),
            "the two recorded runs name different harnesses",
        ),
        (
            comparison.argv(&[], "without"),
            comparison.argv(&[], "with"),
            "compare-without.argv is ",
        ),
    ];
    let exported = export("0.68.0", CBMC, runs);
    for (argv_without, argv_under, reason) in planted {
        comparison.arm("without", &argv_without, "0", &exported);
        comparison.arm("with", &argv_under, "0", &exported);
        let found = refused(comparison.compared());
        assert!(found.starts_with(reason), "{found}");
    }
    comparison.arm("without", &without, "0", &exported);
    comparison.arm("with", &unarmed, "0", &exported);
    let path = comparison.export_path("with");
    assert_eq!(
        refused(comparison.compared()),
        format!(
            "compare-with.argv is ['cargo', 'kani', '-p', 'kestrike', '--lib', '--exact', '--harness']...['-Z', \
             'unstable-options', '--export-json', '{path}'], not cargo kani -p kestrike --lib --exact with \
             its harnesses, -j N, --output-format terse, --target-dir DIR, -Z unstable-options, \
             --export-json {path} and --cbmc-args --max-field-sensitivity-array-size 128"
        )
    );
}

#[test]
fn a_run_that_records_no_exit_or_exits_otherwise_than_0_is_a_tool_failure() {
    let comparison = Comparison::new();
    let all = base();
    let runs: &[Harness] = &[("m::a", "Success", &all)];
    let exported = export("0.68.0", CBMC, runs);
    let failed = "; a harness that runs out of memory or time without them is listed in \
                  argument_only with that run's figures, and no other failed run is compared";
    for (arm, code, reason) in [
        (
            "without",
            "137",
            format!("the run without the cbmc arguments exited 137{failed}"),
        ),
        (
            "with",
            "1",
            format!("the run with the cbmc arguments exited 1{failed}"),
        ),
        (
            "with",
            "\u{ff11}",
            format!("the run with the cbmc arguments exited 1{failed}"),
        ),
        (
            "with",
            "\u{ff11}x",
            "the run with the cbmc arguments records no exit code: invalid literal for int() with \
             base 10: '\u{ff11}x'"
                .to_owned(),
        ),
        (
            "with",
            "",
            "the run with the cbmc arguments records no exit code: invalid literal for int() with \
             base 10: ''"
                .to_owned(),
        ),
    ] {
        comparison.record(runs, runs);
        comparison.arm(arm, &comparison.argv(&["m::a"], arm), code, &exported);
        assert_eq!(refused(comparison.compared()), reason);
    }
    comparison.record(runs, runs);
    comparison.arm(
        "with",
        &comparison.argv(&["m::a"], "with"),
        "\u{0660}",
        &exported,
    );
    assert_eq!(comparison.compared().map(|(_, code)| code).ok(), Some(0));
    comparison.record(runs, runs);
    let argv = comparison.evidence.join("compare-with.argv");
    fs::remove_file(&argv).expect("the argv is removed");
    let found = refused(comparison.compared());
    assert!(found.contains(&argv.display().to_string()), "{found}");
}

/// `spelled` gives each run's argv with its export spelled as `export` gives it for the arm.
fn spelled(comparison: &Comparison, export: impl Fn(&str) -> String) {
    let all = base();
    let runs: &[Harness] = &[("m::a", "Success", &all)];
    comparison.record(runs, runs);
    for arm in ["without", "with"] {
        let argv: Vec<String> = comparison
            .argv(&["m::a"], arm)
            .into_iter()
            .map(|word| {
                if word == comparison.export_path(arm) {
                    export(arm)
                } else {
                    word
                }
            })
            .collect();
        comparison.arm(arm, &argv, "0", &export_of(runs));
    }
}

fn export_of(runs: &[Harness]) -> String {
    export("0.68.0", CBMC, runs)
}

#[test]
fn an_export_spelled_in_another_form_of_its_path_is_the_same_export() {
    let comparison = Comparison::new();
    let evidence = comparison.evidence.display().to_string();
    spelled(&comparison, |arm| {
        format!("{evidence}/./compare-{arm}.json")
    });
    let doubled = PathBuf::from(format!("{evidence}//"));
    let expected = declaration_with_unlisted(&comparison.top).expect("the declaration loads");
    let (names, without, under) =
        compared_runs(&doubled, &expected).expect("the recorded runs read");
    assert_eq!(
        (names, without, under),
        (
            words(&["m::a"]),
            PathBuf::from(comparison.export_path("without")),
            PathBuf::from(comparison.export_path("with"))
        )
    );
    assert_eq!(
        compare(&comparison.top, &doubled)
            .map(|(_, code)| code)
            .ok(),
        Some(0)
    );
    spelled(&comparison, |arm| {
        format!("//{evidence}/compare-{arm}.json")
    });
    assert_eq!(comparison.compared().map(|(_, code)| code).ok(), Some(0));
    spelled(&comparison, |arm| format!("/{evidence}/compare-{arm}.json"));
    let found = refused(comparison.compared());
    assert!(found.starts_with("compare-without.argv is "), "{found}");
    let here = std::env::current_dir().expect("the working directory resolves");
    let up = "../".repeat(here.components().count().saturating_sub(1));
    let relative = PathBuf::from(format!("{up}{}", evidence.trim_start_matches('/')));
    spelled(&comparison, |arm| {
        format!("./{}/compare-{arm}.json", relative.display())
    });
    assert_eq!(
        compare(&comparison.top, &relative)
            .map(|(_, code)| code)
            .ok(),
        Some(0)
    );
}

#[test]
fn a_declared_harness_the_comparison_list_leaves_out_is_compared() {
    let comparison = Comparison::new();
    let all = base();
    comparison.record(&[("m::c", "Success", &all)], &[("m::c", "Success", &all)]);
    let (report, code) = comparison.compared().expect("the comparison runs");
    let report_value = parse(&report).expect("the report parses");
    assert_eq!(code, 0, "{report}");
    assert!(
        matches!(member(&report_value, "equal"), Value::Integer(equal) if *equal == 1u64.into()),
        "{report}"
    );
}

const SPACED: &str = "KANI_COMPARE_SPACED";
const SPACED_CASE: &str =
    "a_long_string_in_the_place_of_the_results_is_refused_in_a_bounded_address_space";

/// `LONG` counts the `k` characters in the string substituted for `verification_results.results`.
const LONG: usize = 16 << 20;

/// The address space of the process that reads the export: the export's text and its parsed
/// string fit, and one JSON string for each of the [`LONG`] code points does not.
const SPACE: libc::rlim_t = 640 << 20;

/// A string of [`LONG`] code points in the place of the results iterates as strings, so the read
/// raises `TypeError` when the reader indexes the first character with a string key. The case
/// reads the export in a process whose address space is [`SPACE`] bytes, where an allocation for
/// each code point fails.
#[test]
fn a_long_string_in_the_place_of_the_results_is_refused_in_a_bounded_address_space() {
    if started_again(SPACED).is_none() {
        let mut again = Command::new(std::env::current_exe().expect("the test executable"));
        let bound = libc::rlimit {
            rlim_cur: SPACE,
            rlim_max: SPACE,
        };
        // SAFETY: the closure runs in the child between fork and exec. It calls `setrlimit`, a
        // system call that takes no lock and allocates nothing, and reads `errno`.
        unsafe {
            again.pre_exec(move || match libc::setrlimit(libc::RLIMIT_AS, &bound) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
        rerun(again, module_path!(), SPACED_CASE, SPACED);
        return;
    }
    let comparison = Comparison::new();
    let all = base();
    comparison.record(&[("m::a", "Success", &all)], &[("m::a", "Success", &all)]);
    let path = comparison.export_path("without");
    let text = format!(
        r#"{{"metadata": {{"kani_version": "0.68.0"}}, "tools": {{"cbmc": "{CBMC}"}},
        "verification_results": {{"results": "{}"}}}}"#,
        "k".repeat(LONG)
    );
    fs::write(&path, text).expect("the export is written");
    assert_eq!(
        refused(comparison.compared()),
        format!(
            "{path} is no `cargo kani --export-json` file: TypeError('string indices must be \
             integers or slices, not str')"
        )
    );
}

/// A lone surrogate has no UTF-8 form, and the recorded argv is UTF-8, so a package that holds
/// one equals no recorded word: the word that spells the surrogate as its escape is refused.
#[test]
fn a_package_with_a_lone_surrogate_matches_no_recorded_word() {
    let comparison = Comparison::new();
    let all = base();
    let runs: &[Harness] = &[("m::a", "Success", &all)];
    let exported = export("0.68.0", CBMC, runs);
    let mut expected = declaration_with_unlisted(&comparison.top).expect("the declaration loads");
    expected.package = Some(parse(r#""\ud800""#).expect("the package parses"));
    for arm in ["without", "with"] {
        let argv = comparison.argv(&["m::a"], arm);
        let argv = argv
            .iter()
            .map(|given| {
                if given == "kestrike" {
                    r"\ud800"
                } else {
                    given
                }
            })
            .map(str::to_owned)
            .collect::<Vec<_>>();
        comparison.arm(arm, &argv, "0", &exported);
    }
    let found = refused(compared_runs(&comparison.evidence, &expected));
    let head = r"compare-without.argv is ['cargo', 'kani', '-p', '\\ud800', '--lib', '--exact', ";
    assert!(found.starts_with(head), "{found}");
    let named = r"not cargo kani -p \ud800 --lib --exact with its harnesses";
    assert!(found.contains(named), "{found}");
}

#[test]
fn a_harness_with_a_lone_surrogate_is_another_than_the_one_that_spells_its_escape() {
    let comparison = Comparison::new();
    let all = base();
    let runs: &[Harness] = &[(r"\ud800", "Success", &all), (r"\\ud800", "Success", &all)];
    comparison.record(runs, runs);
    assert_eq!(
        refused(comparison.compared()),
        format!(
            r"{} holds \ud800, where a comparison holds declared harnesses",
            comparison.export_path("without")
        )
    );
}

#[test]
fn a_package_that_is_no_string_matches_no_recorded_word() {
    let comparison = Comparison::new();
    let all = base();
    let runs: &[Harness] = &[("m::a", "Success", &all)];
    let exported = export("0.68.0", CBMC, runs);
    let mut expected = declaration_with_unlisted(&comparison.top).expect("the declaration loads");
    for (package, word) in [
        ("\"kestrike\"", "kestrike"),
        ("5", "5"),
        ("[\"kestrike\"]", "['kestrike']"),
        ("null", "None"),
    ] {
        expected.package = Some(parse(package).expect("the package parses"));
        for arm in ["without", "with"] {
            let argv = comparison.argv(&["m::a"], arm);
            let argv = argv
                .iter()
                .map(|given| if given == "kestrike" { word } else { given })
                .map(str::to_owned)
                .collect::<Vec<_>>();
            comparison.arm(arm, &argv, "0", &exported);
        }
        let found = compared_runs(&comparison.evidence, &expected);
        if word == "kestrike" {
            assert!(found.is_ok(), "{found:?}");
            continue;
        }
        let found = refused(found);
        let shown = crate::python::repr(&Value::String(crate::text::Text::from(word)));
        let head = format!(
            "compare-without.argv is ['cargo', 'kani', '-p', {shown}, '--lib', '--exact', "
        );
        assert!(found.starts_with(&head), "{found}");
        let named = format!("not cargo kani -p {word} --lib --exact with its harnesses");
        assert!(found.contains(&named), "{found}");
    }
}

const ARM_FILES: [(&str, &str); 6] = [
    ("without", "json"),
    ("without", "argv"),
    ("without", "exit"),
    ("with", "json"),
    ("with", "argv"),
    ("with", "exit"),
];

fn equal_runs(arm: &str, kind: &str) -> (Comparison, String, PathBuf) {
    let comparison = Comparison::new();
    let all = base();
    let runs: &[Harness] = &[("m::a", "Success", &all)];
    comparison.record(runs, runs);
    assert_eq!(comparison.compared().map(|(_, code)| code).ok(), Some(0));
    let name = format!("compare-{arm}.{kind}");
    let path = comparison.evidence.join(&name);
    (comparison, name, path)
}

#[test]
fn a_link_at_an_arm_file_is_refused_with_the_files_name() {
    for (arm, kind) in ARM_FILES {
        let (comparison, name, path) = equal_runs(arm, kind);
        let kept = comparison.top.join(&name);
        fs::rename(&path, &kept).expect("the arm file moves out of the evidence directory");
        symlink(&kept, &path).expect("the link is made");
        assert_eq!(
            refused(comparison.compared()),
            format!("{name} is a symbolic link in the evidence directory")
        );
    }
}

/// A blocking read-only open waits until a writer opens the FIFO.
#[test]
fn a_fifo_without_a_writer_at_an_arm_file_is_refused_at_once() {
    for (arm, kind) in ARM_FILES {
        let (comparison, name, path) = equal_runs(arm, kind);
        fs::remove_file(&path).expect("the arm file is removed");
        mkfifo(&path);
        let (top, evidence) = (comparison.top.clone(), comparison.evidence.clone());
        let found = in_time(move || compare(&top, &evidence));
        assert_eq!(refused(found), format!("{name} is no regular file"));
    }
}

#[test]
fn a_directory_or_a_socket_at_an_arm_file_is_refused_with_the_files_name() {
    let directory = |path: &Path| fs::create_dir(path).expect("the directory is made");
    let planted: [&dyn Fn(&Path); 2] = [&directory, &socket_at];
    for (arm, kind) in ARM_FILES {
        for plant in planted {
            let (comparison, name, path) = equal_runs(arm, kind);
            fs::remove_file(&path).expect("the arm file is removed");
            plant(&path);
            assert_eq!(
                refused(comparison.compared()),
                format!("{name} is no regular file")
            );
        }
    }
}

#[test]
fn an_arm_file_above_the_bound_of_its_kind_is_refused_with_the_files_name() {
    for (arm, kind) in ARM_FILES {
        let (comparison, name, path) = equal_runs(arm, kind);
        let bound = match kind {
            "argv" => ARGV_BOUND,
            "exit" => EXIT_BOUND,
            _ => READ_BOUND,
        };
        let file = fs::File::create(&path).expect("the arm file is emptied");
        file.set_len(bound + 1).expect("the arm file is sized");
        let found = refused(comparison.compared());
        let head: String = found.chars().take(200).collect();
        assert_eq!(head, format!("{name} is larger than {bound} bytes"));
    }
}

#[test]
fn an_exit_code_or_an_argv_at_its_own_bound_is_read_and_one_byte_above_it_is_refused() {
    let room = |length: u64| usize::try_from(length).expect("the bound is a length");
    assert_eq!((ARGV_BOUND, EXIT_BOUND), (6 << 20, 64));
    for arm in ["without", "with"] {
        let (comparison, name, path) = equal_runs(arm, "exit");
        fs::write(&path, format!("0{}", " ".repeat(room(EXIT_BOUND) - 1))).expect("the exit");
        assert_eq!(comparison.compared().map(|(_, code)| code).ok(), Some(0));
        fs::write(&path, format!("0{}", " ".repeat(room(EXIT_BOUND)))).expect("the exit");
        assert_eq!(
            refused(comparison.compared()),
            format!("{name} is larger than {EXIT_BOUND} bytes")
        );

        let (comparison, name, path) = equal_runs(arm, "argv");
        let sized = |length: u64| {
            let mut argv = comparison.argv(&["m::a"], arm);
            let lines = format!("{}\n", argv.join("\n"));
            let padded = room(length) - lines.len() + "target".len();
            let at = argv.iter().position(|word| word == "target");
            argv[at.expect("the argv names its target directory")] = "t".repeat(padded);
            let lines = format!("{}\n", argv.join("\n"));
            assert_eq!(lines.len(), room(length));
            fs::write(&path, lines).expect("the argv is written");
        };
        sized(ARGV_BOUND);
        assert_eq!(comparison.compared().map(|(_, code)| code).ok(), Some(0));
        sized(ARGV_BOUND + 1);
        assert_eq!(
            refused(comparison.compared()),
            format!("{name} is larger than {ARGV_BOUND} bytes")
        );
    }
}

#[test]
fn an_arm_file_the_judge_may_not_open_is_refused_in_its_readers_own_line() {
    for (arm, kind) in ARM_FILES {
        let (comparison, _, path) = equal_runs(arm, kind);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).expect("the mode is set");
        if fs::File::open(&path).is_ok() {
            return;
        }
        let denied = "Permission denied (os error 13)";
        let expected = match kind {
            "argv" => format!("{}: {denied}", path.display()),
            "exit" => format!("the run {arm} the cbmc arguments records no exit code: {denied}"),
            _ => format!("unreadable {}: {denied}", path.display()),
        };
        assert_eq!(refused(comparison.compared()), expected);
    }
}
