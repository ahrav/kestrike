//! Cases on how `verify-receipts credit` judges the workspace lane's `lab-test.txt`, the output of
//! the lab step's run of the owner binary's lab cases, on the bench of [`super::credit`]. The
//! cases take the names of `LAB_CASES` from the text of `scripts/rust-lane.sh` as the words
//! between the declaration's parentheses, and each states its refusal's reason in its own words.

use std::fs;

use kestrike_tools::json::Value;
use kestrike_tools::python::repr_3_9;

use super::credit::{Bench, Copy, assert_credited, assert_refused, named, output, passing};
use super::{cases, declaration, lab_cases, lab_declaration, lane_script};

/// The evidence file that holds the lab step's run of the lab cases.
pub(super) const LOG: &str = "lab-test.txt";
const NO_DIGEST: &str = "the receipt binds no digest for lab-test.txt";

/// `log` is the output of the lab step's `cargo test --bins` whose test binary printed
/// `outcomes`, each a case's name and its outcome as they stand behind `test ` on the case's
/// line. The line of the result is a passing run's in every log.
pub(super) fn log(outcomes: &[String]) -> String {
    let mut text = format!(
        "   Compiling kestrike-aws v0.1.0 (/work/crates/kestrike-aws)\n    Finished `test` profile [optimized + debuginfo] target(s) in 41.86s\n     Running unittests src/bin/kestrike-owner/main.rs (target-lab/debug/deps/kestrike_owner-0123456789abcdef)\n\nrunning {} tests\n",
        outcomes.len()
    );
    for outcome in outcomes {
        text.push_str(&format!("test {outcome}\n"));
    }
    text.push_str("\ntest result: ok. 64 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.18s\n\n");
    text
}

/// `declared` plants the checkout's own `MOUNT_CASE` declaration with `lab` behind it, the
/// passing output of the cases that mount as `unheld.txt`, and `data` as `lab-test.txt`.
fn declared(bench: &mut Bench, lab: &str, data: &[u8]) -> Copy {
    let mounts = cases();
    let copy = bench.planted(&format!("{}\n{lab}", declaration(&lane_script())));
    fs::write(
        copy.evidence.join("unheld.txt"),
        output(&passing(&mounts), &mounts),
    )
    .expect("unheld.txt is written");
    fs::write(copy.evidence.join(LOG), data).expect("lab-test.txt is written");
    copy
}

/// `logged` is [`declared`] with the checkout's own `LAB_CASES` declaration.
fn logged(bench: &mut Bench, data: &[u8]) -> Copy {
    declared(bench, lab_declaration(&lane_script()), data)
}

fn unbound(cases: &[String]) -> String {
    format!(
        "lab-test.txt cannot be read for the run of {} in the lab step: the evidence holds no bytes of a \
         digest the receipt names for it",
        named(cases)
    )
}

fn gap(cases: &[String], outcomes: &[String]) -> String {
    let found = outcomes
        .iter()
        .map(|outcome| Value::String(outcome.as_str().into()))
        .collect();
    format!(
        "lab-test.txt holds the case lines {}, not the one passing run of {} in the lab step",
        repr_3_9(&Value::Array(found)),
        named(cases)
    )
}

fn assert_refused_as(bench: &mut Bench, cases: &[String], name: &str, outcomes: &[String]) {
    let data = log(outcomes);
    let copy = logged(bench, data.as_bytes());
    let reason = gap(cases, outcomes);
    assert_refused(name, &copy, (LOG, data.as_bytes()), &|found| {
        found == reason
    });
}

#[test]
fn the_lab_step_s_whole_log_credits_on_each_path_and_the_receipt_binds_it() {
    let cases = lab_cases();
    let mut bench = Bench::new();
    let green = log(&passing(&cases));
    let copy = logged(&mut bench, green.as_bytes());
    assert_credited("the lab step's log", &copy, (LOG, green.as_bytes()));
}

#[test]
fn evidence_without_the_lab_step_s_log_is_refused_on_each_path() {
    let cases = lab_cases();
    let mut bench = Bench::new();
    let copy = logged(&mut bench, b"");
    fs::remove_file(copy.evidence.join(LOG)).expect("lab-test.txt is removed");
    for (path, report) in [
        ("direct", Bench::direct(&copy)),
        ("import", Bench::imported(&copy)),
    ] {
        assert_eq!(
            (report.code, report.completion(), report.codes()),
            (
                Some(1),
                "completed".to_owned(),
                vec!["missing-result".to_owned(), "unbound-input".to_owned()]
            ),
            "{path}: {:?}",
            report.report
        );
        assert_eq!(report.reasons("unbound-input"), [NO_DIGEST], "{path}");
        assert_eq!(
            report.reasons("missing-result"),
            [unbound(&cases)],
            "{path}"
        );
    }
}

/// A log that lacks one case's line is refused for each case of the list, so no line of another
/// listed case stands in for it; a line that states a failure and a line that stands twice are
/// refused for each case as well, so the credit reads the outcome and the count of each line.
#[test]
fn each_lab_case_s_missing_failed_or_second_line_is_refused_on_each_path() {
    let cases = lab_cases();
    let green = passing(&cases);
    let mut bench = Bench::new();
    for (index, case) in cases.iter().enumerate() {
        let mut missing = green.clone();
        missing.remove(index);
        let mut failed = green.clone();
        failed[index] = format!("{case} ... FAILED");
        let mut twice = green.clone();
        twice.insert(index, green[index].clone());
        for (name, outcomes) in [
            ("no line", missing),
            ("a failed line", failed),
            ("a second passing line", twice),
        ] {
            assert_refused_as(&mut bench, &cases, &format!("{name} of {case}"), &outcomes);
        }
    }
}

#[test]
fn another_case_s_line_a_name_listed_twice_and_a_script_with_no_list_are_refused_on_each_path() {
    let cases = lab_cases();
    let green = passing(&cases);
    let mut bench = Bench::new();
    let other = [&green[..], &["lab_tests::another_case ... ok".to_owned()]].concat();
    assert_refused_as(&mut bench, &cases, "another case's passing line", &other);
    let data = log(&green);
    let twice = [&cases[..3], &cases[..1]].concat();
    let lines: String = twice.iter().map(|name| format!("  {name}\n")).collect();
    let rows = [
        (
            "one twice",
            format!("LAB_CASES=(\n{lines})"),
            format!(
                "scripts/rust-lane.sh lists {} twice in LAB_CASES, the cases lab-test.txt holds the run of",
                cases[0]
            ),
        ),
        (
            "no list",
            format!("LAB_CASE=(\n{lines})"),
            "scripts/rust-lane.sh names no LAB_CASES, the cases lab-test.txt holds the run of"
                .to_owned(),
        ),
    ];
    for (name, lab, reason) in rows {
        let copy = declared(&mut bench, &lab, data.as_bytes());
        assert_refused(name, &copy, (LOG, data.as_bytes()), &|found| {
            found == reason
        });
    }
}
