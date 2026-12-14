//! Each case plants the logs and rosters a rule refuses beside the honest ones, so a control that
//! gained credit from another test's log, another slot's log or a passing run fails here.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::controls::{control_gaps, control_runs};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;

const DECLARED: &str = r#"[
    {"test": "a::first", "diagnostic": "Undefined Behavior: first"},
    {"test": "a::second", "diagnostic": "Undefined Behavior: second"},
    {"test": "a::third", "diagnostic": "Undefined Behavior: third"}
]"#;

const FAILED: &str = "error: test failed, to rerun pass `--lib`\n";

fn parsed(text: &str) -> Value {
    json::parse(text).expect("the case's JSON")
}

fn honest(test: &str, diagnostic: &str) -> String {
    format!("running 1 test\ntest {test} ... error: {diagnostic}\n  --> src/lib.rs:1:1\n{FAILED}")
}

fn runs(roster: &str, logs: &[&str]) -> Vec<String> {
    let scratch = Scratch::new("controls");
    fs::write(scratch.0.join("controls.txt"), roster).unwrap();
    for (at, log) in logs.iter().enumerate() {
        fs::write(scratch.0.join(format!("control-{}.txt", at + 1)), log).unwrap();
    }
    recorded(&scratch.0, DECLARED)
}

fn recorded(evidence: &Path, controls: &str) -> Vec<String> {
    control_runs(evidence, &parsed(controls))
        .unwrap()
        .iter()
        .map(json::line)
        .collect()
}

fn run(test: &str, exit: u32, flags: [bool; 4]) -> String {
    let [recorded, named, diagnostic, failed] = flags;
    format!(
        r#"{{"test": "{test}", "exit": {exit}, "recorded": {recorded}, "named": {named}, "diagnostic": {diagnostic}, "failed": {failed}}}"#
    )
}

const NO_TEST: &str = r#"{"test": null, "exit": null, "recorded": false, "named": false, "diagnostic": false, "failed": false}"#;

#[test]
fn a_malformed_controls_line_is_a_record_of_no_test() {
    let first = honest("a::first", "Undefined Behavior: first");
    let second = honest("a::second", "Undefined Behavior: second");
    for line in [
        "a::first\t1",
        "a::first\t1\tfound\tmore",
        "a::first\t\u{b2}\tfound",
        "a::first\t1234567890\tfound",
        "a::first\t\tfound",
        "a::first\t-1\tfound",
        "a::first 1 found",
        "",
    ] {
        let roster = format!("{line}\na::second\t1\tfound\n");
        assert_eq!(
            runs(&roster, &[&first, &second]),
            [NO_TEST.to_owned(), run("a::second", 1, [true; 4])],
            "{line:?}"
        );
    }
    assert_eq!(
        runs("a::first\t123456789\tabsent\n", &[&first]),
        [run("a::first", 123_456_789, [false, true, true, true])]
    );
}

#[test]
fn a_control_credits_only_from_its_own_bound_log() {
    let test = "a::first";
    let diagnostic = "Undefined Behavior: first";
    let flags = |log: &str| {
        let recorded = runs("a::first\t1\tfound\n", &[log]);
        let [record] = recorded.as_slice() else {
            panic!("one record: {recorded:?}")
        };
        let read = |name: &str| record.contains(&format!(r#""{name}": true"#));
        [read("named"), read("diagnostic"), read("failed")]
    };
    let log = honest(test, diagnostic);
    assert_eq!(flags(&log), [true, true, true]);
    assert_eq!(flags(&log.replace('\n', "\r\n")), [true, true, true]);
    let returned = format!("warning\rtest {test} ... error: {diagnostic}\n{FAILED}");
    assert_eq!(flags(&returned), [true, true, true]);

    let undiagnosed = format!("test {test} ... FAILED\n{FAILED}");
    assert_eq!(flags(&undiagnosed), [true, false, true]);
    let early = format!("test {test} ...\n{FAILED}error: {diagnostic}\n");
    assert_eq!(flags(&early), [true, true, false]);
    let ahead = format!("error: {diagnostic}\n{FAILED}test {test} ... FAILED\n");
    assert_eq!(flags(&ahead), [true, false, false]);
    let unfailed = format!("test {test} ... error: {diagnostic}\n");
    assert_eq!(flags(&unfailed), [true, true, false]);
    let outcome = format!("test {test} ... okay\nerror: {diagnostic}\n{FAILED}");
    assert_eq!(flags(&outcome), [true, true, true]);
    let nameless = format!("{log}test  ... ok\ntest\u{a0}other ... ok\n");
    assert_eq!(flags(&nameless), [true, true, true]);

    for passing in [
        format!("test {test} ... ok\nerror: {diagnostic}\n{FAILED}"),
        format!("test {test} ... ok \t\r\nerror: {diagnostic}\n{FAILED}"),
        format!("test {test} ... ignored\nerror: {diagnostic}\n{FAILED}"),
        format!("{log}test result: ok. 1 passed\n"),
    ] {
        assert_eq!(flags(&passing), [true, false, false], "{passing:?}");
    }
}

#[test]
fn a_log_of_another_test_or_slot_credits_no_control() {
    let first = honest("a::first", "Undefined Behavior: first");
    let second = honest("a::second", "Undefined Behavior: second");
    let third = honest("a::third", "Undefined Behavior: third");
    let unbound = |test: &str| run(test, 1, [true, false, false, false]);
    let one = |log: &str| runs("a::first\t1\tfound\n", &[log]);

    assert_eq!(one(&second), [unbound("a::first")]);
    assert_eq!(one(&format!("{first}{first}")), [unbound("a::first")]);
    assert_eq!(
        one(&format!("{first}test a::other ... ok\n")),
        [unbound("a::first")]
    );
    assert_eq!(
        one(&first.replace("a::first ", "a::first_longer ")),
        [unbound("a::first")]
    );
    assert_eq!(runs("a::first\t1\tfound\n", &[]), [unbound("a::first")]);

    let swapped = runs(
        "a::second\t1\tfound\na::first\t1\tfound\n",
        &[&first, &second],
    );
    assert_eq!(swapped, [unbound("a::second"), unbound("a::first")]);

    let roster =
        "a::first\t1\tfound\na::second\t1\tfound\na::third\t1\tfound\na::first\t1\tfound\n";
    assert_eq!(
        runs(roster, &[&first, &second, &third, &first]),
        [
            run("a::first", 1, [true; 4]),
            run("a::second", 1, [true; 4]),
            run("a::third", 1, [true; 4]),
            unbound("a::first"),
        ]
    );
}

#[test]
fn a_roster_or_a_log_that_is_a_link_or_no_file_is_no_evidence() {
    let first = honest("a::first", "Undefined Behavior: first");
    let unbound = run("a::first", 1, [true, false, false, false]);
    let scratch = Scratch::new("controls-kinds");
    let evidence = scratch.0.as_path();
    let roster = evidence.join("controls.txt");
    let log = evidence.join("control-1.txt");

    assert_eq!(recorded(evidence, DECLARED), [""; 0]);
    fs::write(&roster, "").unwrap();
    assert_eq!(recorded(evidence, DECLARED), [""; 0]);
    fs::write(&roster, "a::first\t1\tfound\n").unwrap();
    fs::create_dir(&log).unwrap();
    assert_eq!(recorded(evidence, DECLARED), [unbound]);
    fs::remove_dir(&log).unwrap();

    let mut bytes = b"\xff\xfe\n".to_vec();
    bytes.extend_from_slice(first.as_bytes());
    fs::write(&log, bytes).unwrap();
    assert_eq!(
        recorded(evidence, DECLARED),
        [run("a::first", 1, [true; 4])]
    );
    let last = r#"[{"test": "a::first", "diagnostic": "missing"},
        {"test": "a::first", "diagnostic": "Undefined Behavior: first"}]"#;
    assert_eq!(recorded(evidence, last), [run("a::first", 1, [true; 4])]);
    let numbered = parsed(r#"[{"test": "a::first", "diagnostic": 7}]"#);
    let fault = control_runs(evidence, &numbered).unwrap_err();
    assert_eq!(fault.class(), "TypeError");
    fs::remove_file(&log).unwrap();

    fs::write(evidence.join("held.txt"), &first).unwrap();
    for target in ["held.txt", "nothing.txt"] {
        symlink(target, &log).unwrap();
        let fault = control_runs(evidence, &parsed(DECLARED)).unwrap_err();
        assert_eq!(fault.class(), "OSError", "{target}");
        assert!(
            fault.to_string().contains("control-1.txt"),
            "{target}: {fault}"
        );
        fs::remove_file(&log).unwrap();
    }

    fs::rename(&roster, evidence.join("roster.txt")).unwrap();
    for target in ["roster.txt", "nothing.txt"] {
        symlink(target, &roster).unwrap();
        let fault = control_runs(evidence, &parsed(DECLARED)).unwrap_err();
        assert_eq!(fault.class(), "OSError", "{target}");
        fs::remove_file(&roster).unwrap();
    }
    fs::create_dir(&roster).unwrap();
    assert!(control_runs(evidence, &parsed(DECLARED)).is_err());
    fs::remove_dir(&roster).unwrap();
    fs::write(&roster, b"a::first\t1\t\xff\n").unwrap();
    let fault = control_runs(evidence, &parsed(DECLARED)).unwrap_err();
    assert_eq!(fault.class(), "UnicodeDecodeError");

    fs::remove_file(&roster).unwrap();
    for controls in [
        r#"{"test": "a::first"}"#,
        r#"[{"diagnostic": "d"}]"#,
        r#"[{"test": "a::first"}]"#,
        r#"[{"test": ["a::first"], "diagnostic": "d"}]"#,
        r#"["a::first"]"#,
    ] {
        assert!(
            control_runs(evidence, &parsed(controls)).is_err(),
            "{controls}"
        );
    }
}

fn gaps(controls: &str) -> Vec<String> {
    let receipt = parsed(&format!(r#"{{"controls": {controls}}}"#));
    control_gaps(&receipt, &parsed(DECLARED))
        .unwrap()
        .iter()
        .map(Text::to_string)
        .collect()
}

fn credited(test: &str) -> String {
    run(test, 1, [true; 4])
}

#[test]
fn a_roster_that_is_no_prefix_is_refused_whole() {
    let declared = "['a::first', 'a::second', 'a::third']";
    let refused = |recorded: &str| {
        vec![format!(
            "controls.txt names {recorded}, not a prefix of the inventory's controls {declared}"
        )]
    };
    let [first, second, third] = ["a::first", "a::second", "a::third"].map(credited);
    assert_eq!(
        gaps(&format!("[{second}, {first}, {third}]")),
        refused("['a::second', 'a::first', 'a::third']")
    );
    assert_eq!(
        gaps(&format!("[{NO_TEST}, {second}, {third}]")),
        refused("[None, 'a::second', 'a::third']")
    );
    assert_eq!(
        gaps(&format!("[{first}, {second}, {third}, {first}]")),
        refused("['a::first', 'a::second', 'a::third', 'a::first']")
    );
    assert_eq!(gaps(&format!("[{second}]")), refused("['a::second']"));

    assert_eq!(gaps(&format!("[{first}, {second}, {third}]")), [""; 0]);
    let absent = |test: &str| format!("control {test} has no recorded failing run");
    assert_eq!(
        gaps(&format!("[{first}]")),
        [absent("a::second"), absent("a::third")]
    );
    let none = [absent("a::first"), absent("a::second"), absent("a::third")];
    assert_eq!(gaps("[]"), none);
    assert_eq!(gaps("null"), none);
    let unrecorded = control_gaps(&parsed("{}"), &parsed(DECLARED)).unwrap();
    assert_eq!(unrecorded.len(), 3);

    for (receipt, class) in [
        ("[]", "AttributeError"),
        (r#"{"controls": "a::first"}"#, "TypeError"),
        (r#"{"controls": ["a::first"]}"#, "TypeError"),
        (r#"{"controls": [{"exit": 1}]}"#, "KeyError"),
    ] {
        let fault = control_gaps(&parsed(receipt), &parsed(DECLARED)).unwrap_err();
        assert_eq!(fault.class(), class, "{receipt}");
    }
    let unlisted = control_gaps(&parsed("{}"), &parsed(r#"{"test": "a::first"}"#));
    assert_eq!(unlisted.unwrap_err().class(), "TypeError");
}

#[test]
fn each_control_is_refused_by_its_first_gap() {
    let one = |members: &str| {
        let receipt = parsed(&format!(
            r#"{{"controls": [{{"test": "a::first", {members}}}]}}"#
        ));
        let controls = parsed(r#"[{"test": "a::first", "diagnostic": "d"}]"#);
        control_gaps(&receipt, &controls).map(|gaps| {
            gaps.iter()
                .map(|gap| {
                    gap.to_string()
                        .replacen("control a::first", "", 1)
                        .trim_start_matches("'s ")
                        .trim()
                        .to_owned()
                })
                .collect::<Vec<_>>()
        })
    };
    let whole = r#""named": true, "diagnostic": true, "failed": true, "recorded": true"#;
    assert_eq!(one(&format!(r#""exit": 1, {whole}"#)).unwrap(), [""; 0]);
    assert_eq!(one(&format!(r#""exit": "1", {whole}"#)).unwrap(), [""; 0]);
    assert_eq!(one(&format!(r#""exit": 101, {whole}"#)).unwrap(), [""; 0]);

    let unnamed = ["log holds no single run of that test"];
    assert_eq!(one(r#""named": false"#).unwrap(), unnamed);
    assert_eq!(one(r#""exit": 0, "diagnostic": false"#).unwrap(), unnamed);

    for exit in [
        "0", "false", "0.0", "124", "125", "129", "130.0", "137", "143",
    ] {
        let said = if exit == "false" { "False" } else { exit };
        assert_eq!(
            one(&format!(r#""exit": {exit}, {whole}"#)).unwrap(),
            [format!(
                "exited {said} with its diagnostic found in its log"
            )],
            "{exit}"
        );
    }
    let undiagnosed = r#""exit": 1, "named": true, "diagnostic": false, "failed": true"#;
    assert_eq!(
        one(undiagnosed).unwrap(),
        ["exited 1 with its diagnostic absent in its log"]
    );
    let unfailed = r#""exit": 1, "named": true, "diagnostic": true, "failed": false"#;
    assert_eq!(
        one(unfailed).unwrap(),
        ["log shows no failed test executable"]
    );
    let absent = ["controls.txt line records its diagnostic absent, its log holds it"];
    for recorded in ["false", "1", r#""found""#] {
        let members = format!(
            r#""exit": 1, "named": true, "diagnostic": true, "failed": true, "recorded": {recorded}"#
        );
        assert_eq!(one(&members).unwrap(), absent, "{recorded}");
    }
    let unrecorded = r#""exit": 1, "named": true, "diagnostic": true, "failed": true"#;
    assert_eq!(one(unrecorded).unwrap(), absent);

    assert_eq!(one(r#""named": true"#).unwrap_err().class(), "KeyError");
    let lacking = one(r#""named": true, "exit": 0"#).unwrap_err();
    assert_eq!(lacking.to_string(), "KeyError: 'diagnostic'");
}
