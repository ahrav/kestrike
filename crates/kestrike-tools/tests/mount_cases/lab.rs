//! Cases on how `verify-receipts credit` judges the workspace lane's `lab-test.txt`, the output of
//! the lab step's run of the owner binary's lab cases with, behind it, the line by which the lane
//! says that each of its lab commands returned 0, on the bench of [`super::credit`]. The cases
//! take the names of `LAB_CASES` from the text of `scripts/rust-lane.sh` as the words between the
//! declaration's parentheses, and each states its refusal's reason and that line in its own
//! words.

use std::fs;

use kestrike_tools::json::Value;
use kestrike_tools::python::repr_3_9;

use super::credit::{Bench, Copy, assert_credited, assert_refused, named, output, passing};
use super::{cases, declaration, lab_cases, lab_declaration, lane_script};

/// The evidence file that holds the lab step's run of the lab cases.
pub(super) const LOG: &str = "lab-test.txt";
const NO_DIGEST: &str = "the receipt binds no digest for lab-test.txt";
/// The end line: the line the lane appends to `lab-test.txt` behind the last of its lab commands,
/// which stands there only where each of those commands returned 0.
pub(crate) const END: &str = "lab commands ended: every command returned 0";
/// An end line that states a command's failure.
const FAILED: &str = "lab commands ended: lab-doc returned 101";

/// `run` is the output of the lab step's `cargo test --bins` whose test binary printed
/// `outcomes`, each a case's name and its outcome as they stand behind `test ` on the case's
/// line, up to the last of those lines: a log cut there holds no result and no end.
fn run(outcomes: &[String]) -> String {
    let mut text = format!(
        "   Compiling kestrike-aws v0.1.0 (/work/crates/kestrike-aws)\n    Finished `test` profile [optimized + debuginfo] target(s) in 41.86s\n     Running unittests src/bin/kestrike-owner/main.rs (target-lab/debug/deps/kestrike_owner-0123456789abcdef)\n\nrunning {} tests\n",
        outcomes.len()
    );
    for outcome in outcomes {
        text.push_str(&format!("test {outcome}\n"));
    }
    text
}

/// `ended` is [`run`] with the result line of a passing run behind it, as the test command
/// leaves the log where it returns, and then each line of `ends`, the end lines.
fn ended(outcomes: &[String], ends: &[&str]) -> String {
    let mut text = run(outcomes);
    text.push_str("\ntest result: ok. 64 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.18s\n\n");
    for end in ends {
        text.push_str(&format!("{end}\n"));
    }
    text
}

/// `log` is the whole log of a lane whose every lab command returned 0: [`ended`] with the one
/// end line, [`END`], as its last.
pub(super) fn log(outcomes: &[String]) -> String {
    ended(outcomes, &[END])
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

pub(super) fn unbound(cases: &[String]) -> String {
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

/// `unended` is the refusal of a log whose end lines are `ends`, in the log's order, where they
/// are not the one line [`END`] as the log's last.
fn unended(ends: &[&str]) -> String {
    let found = ends
        .iter()
        .map(|end| Value::String((*end).into()))
        .collect();
    format!(
        "lab-test.txt holds the end lines {}, not the one line '{END}' as its last, which the lane writes \
         behind the last of its lab commands",
        repr_3_9(&Value::Array(found))
    )
}

#[test]
fn the_lab_step_s_whole_log_credits_on_each_path_and_the_receipt_binds_it() {
    let cases = lab_cases();
    let mut bench = Bench::new();
    let green = log(&passing(&cases));
    assert!(green.ends_with(&format!("\n{END}\n")), "{green}");
    let copy = logged(&mut bench, green.as_bytes());
    assert_credited("the lab step's log", &copy, (LOG, green.as_bytes()));
}

/// The lane writes the end line behind the last of its lab commands alone, so a lane that is
/// lost among them leaves a log with no end line. Such a log can hold the passing line of every
/// listed case: the test command prints them ahead of its return, and the lane's later lab
/// commands run behind it. The rows are the log cut behind the last passing line and the test
/// command's whole output; each rejects a credit that reads the cases' lines alone.
#[test]
fn a_log_with_every_passing_line_and_no_end_is_refused_on_each_path() {
    let cases = lab_cases();
    let green = passing(&cases);
    let mut bench = Bench::new();
    let rows = [
        ("a log cut behind the last passing line", run(&green)),
        ("the test command's whole output", ended(&green, &[])),
    ];
    for (name, data) in rows {
        let copy = logged(&mut bench, data.as_bytes());
        let reason = unended(&[]);
        assert_refused(name, &copy, (LOG, data.as_bytes()), &|found| {
            found == reason
        });
    }
}

/// An end line that states a command's failure rejects a credit that takes any line of the end
/// line's opening; the end line twice rejects one that reads the last line alone; and the end
/// line with a line behind it rejects one that counts the end line wherever it stands.
#[test]
fn an_end_that_states_a_failure_stands_twice_or_is_not_the_last_line_is_refused_on_each_path() {
    let cases = lab_cases();
    let green = passing(&cases);
    let mut bench = Bench::new();
    let behind = format!("{}a line written behind the end line\n", log(&green));
    let rows: [(&str, String, &[&str]); 4] = [
        (
            "an end that states a failure",
            ended(&green, &[FAILED]),
            &[FAILED],
        ),
        (
            "a failed end ahead of the passing one",
            ended(&green, &[FAILED, END]),
            &[FAILED, END],
        ),
        ("the end twice", ended(&green, &[END, END]), &[END, END]),
        ("a line behind the end", behind, &[END]),
    ];
    for (name, data, ends) in rows {
        let copy = logged(&mut bench, data.as_bytes());
        let reason = unended(ends);
        assert_refused(name, &copy, (LOG, data.as_bytes()), &|found| {
            found == reason
        });
    }
}

/// The test harness prints the cases' lines in the order its threads end them, so a whole log
/// holds them in another order than the declaration: such a log credits, which rejects a credit
/// that asks the declaration's order. The same log with one more line of a case the list lacks,
/// in the outcome `ignored` and in `FAILED`, is refused, which rejects a credit that counts the
/// passing lines alone for a line too many.
#[test]
fn the_passing_lines_in_another_order_credit_and_an_unlisted_case_s_line_in_any_outcome_is_refused()
{
    let cases = lab_cases();
    let mut reversed = passing(&cases);
    reversed.reverse();
    assert_ne!(reversed, passing(&cases));
    let mut bench = Bench::new();
    let green = log(&reversed);
    let copy = logged(&mut bench, green.as_bytes());
    assert_credited("another order", &copy, (LOG, green.as_bytes()));
    for outcome in ["ignored", "FAILED"] {
        let other = format!("lab_tests::another_case ... {outcome}");
        let outcomes = [&reversed[..], &[other]].concat();
        let name = format!("an unlisted case's line in the outcome {outcome}");
        assert_refused_as(&mut bench, &cases, &name, &outcomes);
    }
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
