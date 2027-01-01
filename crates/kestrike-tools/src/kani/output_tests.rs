use std::collections::{BTreeMap, BTreeSet};

use super::{
    Blocks, HarnessResult, blocks, cbmc_versions, exit_status, failed_checks, judge_batch,
    judge_harness, summaries,
};
use crate::genmc::refusal::{Code, Error, Refusal};
use crate::json::{Integer, Value};
use crate::kani::{Declaration, Harness};
use crate::python::repr;
use crate::text::Text;

const VERSION: &str = "Kani Rust Verifier 0.68.0 (cargo plugin)";
const NAMES: [&str; 3] = ["a::proof", "b::proof", "c::proof"];
const RESULT_LINES: &str = "result lines; a credited result is exactly VERIFICATION RESULT:, \
     its check summary, its cover summary, VERIFICATION:- SUCCESSFUL and Verification Time";
const OUTSIDE: &str = "a credited run prints its harness starts and results, then ends with \
     Manual Harness Summary: and its Complete line";

fn owned(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

fn verified(checks: u64, covers: u64, unreachable: u64) -> Vec<String> {
    let status = if unreachable == 0 {
        String::new()
    } else {
        format!(" ({unreachable} unreachable)")
    };
    vec![
        "VERIFICATION RESULT:".to_owned(),
        format!("** 0 of {checks} failed{status}"),
        format!("** {covers} of {covers} cover properties satisfied"),
        "VERIFICATION:- SUCCESSFUL".to_owned(),
        "Verification Time: 1.25s".to_owned(),
    ]
}

fn harness(covers: u64, unreachable: u64) -> Harness {
    Harness {
        covers: Integer::from(covers),
        unreachable: Integer::from(unreachable),
    }
}

fn tool_failure(reason: &str) -> Refusal {
    Refusal::new(Code::ToolFailure, reason.to_owned())
}

fn mismatch(reason: &str) -> Refusal {
    Refusal::new(Code::Mismatch, reason.to_owned())
}

fn declaration(kani: &str) -> Declaration {
    Declaration {
        declared: Value::Null,
        kani: kani.to_owned(),
        package: Some(Value::String(Text::from("kestrike"))),
        cbmc: Vec::new(),
        sources: Vec::new(),
        harnesses: NAMES
            .iter()
            .map(|name| ((*name).to_owned(), harness(2, 0)))
            .collect(),
        profiles: BTreeMap::new(),
        budgets: BTreeMap::new(),
        weights: BTreeMap::new(),
        gaps: Vec::new(),
        closures: BTreeMap::new(),
        trusts: BTreeMap::new(),
    }
}

/// A terse `-j 2` run of `names`: harness `index` starts on thread `index % 2` and its result
/// follows a `Thread {thread}: ` marker with one trailing space. `run_text` prefixes each `**` line
/// with one space.
fn run_text(names: &[&str], results: &BTreeMap<&str, Vec<String>>, complete: &str) -> String {
    let mut lines = owned(&[
        VERSION,
        "CBMC 6.11.0",
        "    Finished `dev` profile target(s) in 1.0s",
    ]);
    for (index, name) in names.iter().enumerate() {
        let thread = index % 2;
        lines.push(format!("Thread {thread}: Checking harness {name}..."));
        lines.push(format!("Thread {thread}: "));
        let result = results
            .get(name)
            .cloned()
            .unwrap_or_else(|| verified(40, 2, 0));
        lines.extend(result.into_iter().map(|line| {
            if line.starts_with("**") {
                format!(" {line}")
            } else {
                line
            }
        }));
    }
    lines.extend(owned(&["Manual Harness Summary:", complete, ""]));
    lines.join("\n")
}

fn credited(count: usize) -> String {
    format!("Complete - {count} successfully verified harnesses, 0 failures, {count} total.")
}

fn batch_names() -> Vec<String> {
    owned(&NAMES)
}

fn batch(text: &str, code: u64) -> Result<BTreeMap<String, HarnessResult>, Error> {
    judge_batch(
        &declaration("0.68.0"),
        &Text::from(VERSION),
        &batch_names(),
        code,
        text,
    )
}

fn batch_refusal(text: &str, code: u64) -> Refusal {
    match batch(text, code) {
        Err(Error::Refusal(refusal)) => refusal,
        other => panic!("a refusal, got {other:?}"),
    }
}
/// What Kani prints of a batch of the one harness `a::proof` that failed `count` checks, whose lines
/// are `checks`.
fn failed_run(count: usize, checks: &str) -> String {
    format!(
        "{VERSION}\nCBMC 6.11.0\nThread 0: Checking harness a::proof...\nThread 0: \n\
         VERIFICATION RESULT:\n ** {count} of 40 failed\n\n ** 2 of 2 cover properties satisfied\n\n\
         {checks}\nVERIFICATION:- FAILED\nVerification Time: 1.25s\n\nManual Harness Summary:\n\
         Verification failed for - a::proof\n\
         Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n"
    )
}

/// A failed run that went to its end gives each description byte for byte, with the white space at its
/// ends, whatever its covers say. A run that fails no check, one that ends ahead of its verdict or of
/// the batch's last line, a description of two lines, a count that its descriptions do not meet and an
/// exit other than 1 give none.
#[test]
fn a_failed_run_gives_the_whole_description_of_each_failed_check() {
    let read = |text: &str, code: u64| {
        let read = failed_checks(
            &declaration("0.68.0"),
            &Text::from(VERSION),
            "a::proof",
            code,
            text,
        );
        read.map_err(|refused| refused.to_string())
    };
    let check = |description: &str| {
        format!("Failed Checks: {description}\n File: \"src/a.rs\", line 7, in a::proof\n")
    };
    let two = check("assertion failed: x") + &check("  y \t");
    let described = Ok(owned(&["assertion failed: x", "  y \t"]));
    assert_eq!(read(&failed_run(2, &two), 1), described);
    let uncovered = failed_run(2, &two).replace("** 2 of 2 cover", "** 1 of 2 cover");
    assert_eq!(read(&uncovered, 1), described);
    let whole = failed_run(1, &check("assertion failed: x"));
    let (ahead_of_verdict, _) = whole.split_once("VERIFICATION:- FAILED").unwrap();
    let (ahead_of_end, _) = whole.split_once("Complete - ").unwrap();
    let (ahead_of_summary, _) = whole.split_once("Manual Harness Summary:").unwrap();
    let stray = failed_run(0, &check("assertion failed: x")).replace("** 2 of 2", "** 1 of 2");
    for (text, code, why) in [
        (stray, 1, "prints no one check summary with a failed check"),
        (ahead_of_verdict.to_owned(), 1, "a failed result is"),
        (ahead_of_summary.to_owned(), 1, "ends with []"),
        (ahead_of_end.to_owned(), 1, "ends with ['Manual"),
        (
            failed_run(1, &check("assertion failed: x\nand more")),
            1,
            "'Failed Checks: assertion failed: x', 'and more', 'File: ",
        ),
        (
            failed_run(1, &check("y\nFailed Checks: assertion failed: x")),
            1,
            "'Failed Checks: y'",
        ),
        (failed_run(3, &two), 1, "describes 2 of its 3 failed checks"),
        (
            whole.replace("VERIFICATION:- FAILED", "VERIFICATION:- SUCCESSFUL"),
            1,
            "a failed result is",
        ),
        (whole.clone(), 0, "fails in a run that exited 0"),
        (whole.clone(), 101, "fails in a run that exited 101"),
        (whole.replace("0.68.0", "0.67.0"), 1, "the run reports Kani"),
    ] {
        let refused = read(&text, code).expect_err(why);
        assert!(refused.contains(why), "{why}: {refused}");
    }
}

/// The result on a thread belongs to the later start; `blocks` keeps the earlier name in
/// `started`.
#[test]
fn a_start_replaces_the_name_on_its_thread() {
    let text = "Thread 0: Checking harness a::proof...\nThread 0: Checking harness b::proof...\nThread 0:\nVERIFICATION RESULT:\nVerification Time: 1s\n";
    let found = blocks(text).unwrap();
    assert_eq!(
        found,
        Blocks {
            found: BTreeMap::from([(
                "b::proof".to_owned(),
                owned(&["VERIFICATION RESULT:", "Verification Time: 1s"])
            )]),
            started: BTreeSet::from(["a::proof".to_owned(), "b::proof".to_owned()]),
            unclaimed: Vec::new(),
        }
    );
}

/// A second opening on one thread triggers a tool failure; an intervening start assigns the second
/// opening to the new harness.
#[test]
fn a_result_takes_the_name_off_its_thread() {
    let twice = "Thread 0: Checking harness a::proof...\nThread 0:\nThread 0:\n";
    assert_eq!(
        blocks(twice),
        Err(tool_failure(
            "thread 0 reports a result for no started harness"
        ))
    );
    let restarted = "Thread 0: Checking harness a::proof...\nThread 0:\nThread 0: Checking harness b::proof...\nThread 0:\n";
    let found = blocks(restarted).unwrap();
    assert_eq!(
        found.found.keys().collect::<Vec<_>>(),
        ["a::proof", "b::proof"]
    );
}

/// `Thread 01:` and `Thread 1:` are two threads, and the Arabic-Indic digit U+0663 names a thread
/// as an ASCII digit does.
#[test]
fn threads_pair_by_the_text_of_their_digits() {
    let other = "Thread 01: Checking harness a::proof...\nThread 1:\n";
    assert_eq!(
        blocks(other),
        Err(tool_failure(
            "thread 1 reports a result for no started harness"
        ))
    );
    for thread in ["01", "\u{663}"] {
        let same = format!("Thread {thread}: Checking harness a::proof...\nThread {thread}:\n");
        let found = blocks(&same).unwrap();
        assert_eq!(
            found.found,
            BTreeMap::from([("a::proof".to_owned(), Vec::new())]),
            "{thread}"
        );
    }
}

#[test]
fn an_opening_with_no_started_harness_is_refused() {
    assert_eq!(
        blocks("Thread 3:\n"),
        Err(tool_failure(
            "thread 3 reports a result for no started harness"
        ))
    );
}

/// `blocks` reports a harness's second result before it checks for repeated starts.
#[test]
fn a_harness_with_two_results_is_refused() {
    let text = "Thread 0: Checking harness a::proof...\nThread 0:\nThread 1: Checking harness a::proof...\nThread 1:\n";
    assert_eq!(
        blocks(text),
        Err(tool_failure("a::proof reports two results"))
    );
}

#[test]
fn names_started_more_than_once_are_refused_sorted() {
    let starts = |names: &[&str]| {
        names
            .iter()
            .enumerate()
            .map(|(thread, name)| format!("Thread {thread}: Checking harness {name}...\n"))
            .collect::<String>()
    };
    assert_eq!(
        blocks(&starts(&["c", "b", "a", "c", "b"])),
        Err(tool_failure("harnesses ['b', 'c'] start more than once"))
    );
    let once = blocks(&starts(&["c", "b", "a"])).unwrap();
    assert_eq!(
        once.started,
        BTreeSet::from(["a".to_owned(), "b".to_owned(), "c".to_owned()])
    );
}

/// `blocks` skips the preamble and collects subsequent non-empty lines outside result blocks in
/// `unclaimed`, preserving their order. `blocks` skips empty lines throughout.
#[test]
fn lines_outside_results_are_dropped_ahead_of_the_first_start_and_unclaimed_behind_it() {
    let text = "Kani Rust Verifier 0.68.0\nCBMC 6.11.0\n\nThread 0: Checking harness a::proof...\nstray\n\nThread 0:\nVERIFICATION RESULT:\n\nVerification Time: 2s\nManual Harness Summary:\nComplete - 1 successfully verified harnesses, 0 failures, 1 total.\n";
    assert_eq!(
        blocks(text).unwrap(),
        Blocks {
            found: BTreeMap::from([(
                "a::proof".to_owned(),
                owned(&["VERIFICATION RESULT:", "Verification Time: 2s"])
            )]),
            started: BTreeSet::from(["a::proof".to_owned()]),
            unclaimed: owned(&[
                "stray",
                "Manual Harness Summary:",
                "Complete - 1 successfully verified harnesses, 0 failures, 1 total."
            ]),
        }
    );
}
/// A `Verification Time:` line closes the result, and `blocks` records the subsequent stray line in
/// `unclaimed`. `Verification Time` without the colon leaves the result open, so `blocks` includes
/// the following stray line in the result.
#[test]
fn the_time_line_closes_a_result() {
    let closed =
        "Thread 0: Checking harness a::proof...\nThread 0:\nVerification Time: 1s\nafter\n";
    let found = blocks(closed).unwrap();
    assert_eq!(found.found["a::proof"], owned(&["Verification Time: 1s"]));
    assert_eq!(found.unclaimed, owned(&["after"]));
    let open = "Thread 0: Checking harness a::proof...\nThread 0:\nVerification Time\nafter\n";
    let found = blocks(open).unwrap();
    assert_eq!(
        found.found["a::proof"],
        owned(&["Verification Time", "after"])
    );
    assert_eq!(found.unclaimed, Vec::<String>::new());
}

#[test]
fn lines_split_and_strip_at_the_code_points_python_takes() {
    let text = "\u{3000}Thread 0: Checking harness a::proof...\u{1f}\u{2028}Thread 0:\u{85}VERIFICATION RESULT:\u{1c}Verification Time: 1s";
    assert_eq!(
        blocks(text).unwrap().found,
        BTreeMap::from([(
            "a::proof".to_owned(),
            owned(&["VERIFICATION RESULT:", "Verification Time: 1s"])
        )])
    );
}

#[test]
fn cbmc_versions_are_the_stripped_lines_that_open_with_cbmc() {
    assert_eq!(
        cbmc_versions([" CBMC 6.11.0 ", "CBMC", "xCBMC 1", "CBMC  2", "\tCBMC 3"]),
        owned(&["6.11.0", " 2", "3"])
    );
}

#[test]
fn a_summary_gives_its_counts_in_each_status_form() {
    let lines = owned(&[
        "** 1 of 40 failed",
        "** 0 of 40 failed (2 undetermined)",
        "** 0 of 40 failed (3 unreachable)",
        "** 0 of 40 failed (2 undetermined,3 unreachable)",
        "* 9 of 9 failed",
        "** 9 of 9 cover properties satisfied",
    ]);
    assert_eq!(
        summaries(&lines, "failed", "a::proof", "check summary"),
        Ok(vec![
            [1, 40, 0, 0],
            [0, 40, 2, 0],
            [0, 40, 0, 3],
            [0, 40, 2, 3]
        ])
    );
}

/// `summaries` reports a malformed single-spaced summary line and quotes its first 80 code points in
/// the error. `summaries` skips lines outside that shape.
#[test]
fn a_summary_shaped_line_must_match_whole() {
    let long = format!("** 1 of 40 failed {}", "\u{e9}".repeat(80));
    let quoted = format!("'** 1 of 40 failed {}'", "\u{e9}".repeat(62));
    for (line, shown) in [
        (
            "** 1 of 40 failed (0 unreachable)",
            "'** 1 of 40 failed (0 unreachable)'",
        ),
        (
            "** 1 of 40 failed (03 unreachable)",
            "'** 1 of 40 failed (03 unreachable)'",
        ),
        (
            "** 1 of 40 failed (1 unreachable,1 undetermined)",
            "'** 1 of 40 failed (1 unreachable,1 undetermined)'",
        ),
        ("** 1 of 40 failedX", "'** 1 of 40 failedX'"),
        ("** 1 of 40 failed\t", "'** 1 of 40 failed\\t'"),
        ("** \u{663} of 40 failed", "'** \u{663} of 40 failed'"),
        (
            "** 1 of 9999999999999999999 failed",
            "'** 1 of 9999999999999999999 failed'",
        ),
        (&long, &quoted),
    ] {
        assert_eq!(
            summaries(&owned(&[line]), "failed", "a::proof", "check summary"),
            Err(tool_failure(&format!(
                "a::proof prints a malformed check summary line: {shown}"
            ))),
            "{line}"
        );
    }
    for line in [
        "** 1  of 40 failed",
        "**1 of 40 failed",
        "** 1 of 40failed",
        " ** 1 of 40 failed",
    ] {
        assert_eq!(
            summaries(&owned(&[line]), "failed", "a::proof", "check summary"),
            Ok(Vec::new()),
            "{line}"
        );
    }
}

#[test]
fn a_count_of_eighteen_digits_parses() {
    let lines = owned(&["** 0 of 999999999999999999 failed (999999999999999999 unreachable)"]);
    assert_eq!(
        summaries(&lines, "failed", "a::proof", "check summary"),
        Ok(vec![[
            0,
            999_999_999_999_999_999,
            0,
            999_999_999_999_999_999
        ]])
    );
}

/// The failed, undetermined and unreachable counts sum to at most the total.
#[test]
fn counts_past_the_total_are_refused() {
    let over = owned(&["** 1 of 2 failed (1 undetermined,1 unreachable)"]);
    assert_eq!(
        summaries(&over, "failed", "a::proof", "check summary"),
        Err(tool_failure(
            "a::proof prints a check summary line whose counts exceed its total: '** 1 of 2 failed (1 undetermined,1 unreachable)'"
        ))
    );
    let at = owned(&["** 1 of 3 failed (1 undetermined,1 unreachable)"]);
    assert_eq!(
        summaries(&at, "failed", "a::proof", "check summary"),
        Ok(vec![[1, 3, 1, 1]])
    );
}
fn judged(declared: &Harness, lines: &[String]) -> Result<HarnessResult, Refusal> {
    judge_harness("a::proof", declared, lines)
}

fn replaced(mut lines: Vec<String>, at: usize, line: &str) -> Vec<String> {
    line.clone_into(&mut lines[at]);
    lines
}

/// The seconds are the double nearest the decimal: thirty fraction digits just above the midpoint
/// of 1 and the next double round up, and just below it round down.
#[test]
fn a_credited_result_gives_its_counts_and_the_nearest_double() {
    let up = replaced(
        verified(45, 5, 44),
        4,
        "Verification Time: 1.000000000000000111022302462516s",
    );
    let result = judged(&harness(5, 44), &up).unwrap();
    assert_eq!(
        result,
        HarnessResult {
            checks: 45,
            unreachable: 44,
            covers: Integer::from(5_u64),
            seconds: f64::from_bits(1.0_f64.to_bits() + 1),
        }
    );
    assert_eq!(
        repr(&result.to_value()),
        "{'checks': 45, 'covers': 5, 'seconds': 1.0000000000000002, 'unreachable': 44}"
    );
    let down = replaced(
        verified(45, 5, 44),
        4,
        "Verification Time: 1.000000000000000111022302462515s",
    );
    assert_eq!(judged(&harness(5, 44), &down).unwrap().seconds, 1.0);
}

#[test]
fn a_result_without_one_check_summary_is_refused_first() {
    let none = owned(&[
        "VERIFICATION RESULT:",
        "** 0 of 2 cover properties satisfied",
    ]);
    assert_eq!(
        judged(&harness(2, 3), &none),
        Err(tool_failure("a::proof prints 0 check summary lines"))
    );
    let two = owned(&["** 1 of 40 failed", "** 0 of 40 failed"]);
    assert_eq!(
        judged(&harness(2, 3), &two),
        Err(tool_failure("a::proof prints 2 check summary lines"))
    );
}

#[test]
fn a_failed_check_is_a_mismatch_ahead_of_an_undetermined_one() {
    let lines = owned(&["** 1 of 40 failed (2 undetermined)"]);
    assert_eq!(
        judged(&harness(2, 3), &lines),
        Err(mismatch("a::proof fails 1 of 40 checks"))
    );
}

#[test]
fn a_result_of_no_check_is_refused() {
    let lines = owned(&["** 0 of 0 failed"]);
    assert_eq!(
        judged(&harness(2, 3), &lines),
        Err(tool_failure("a::proof checked no property"))
    );
}

#[test]
fn an_undetermined_check_is_a_mismatch() {
    let lines = owned(&["** 0 of 40 failed (3 undetermined,37 unreachable)"]);
    assert_eq!(
        judged(&harness(2, 3), &lines),
        Err(mismatch("a::proof leaves 3 of 40 checks undetermined"))
    );
}

#[test]
fn a_result_that_reaches_no_check_is_refused() {
    let lines = verified(44, 5, 44);
    assert_eq!(
        judged(&harness(5, 44), &lines),
        Err(tool_failure("a::proof reaches none of its 44 checks"))
    );
    assert_eq!(
        judged(&harness(5, 44), &verified(45, 5, 44))
            .unwrap()
            .checks,
        45
    );
}

#[test]
fn covers_other_than_every_declared_one_satisfied_are_a_mismatch() {
    let base = verified(40, 2, 0);
    let without = |cover: Option<&str>| {
        let mut lines = owned(&["** 0 of 40 failed"]);
        lines.extend(cover.map(str::to_owned));
        lines
    };
    for (lines, reason) in [
        (
            without(None),
            "a::proof satisfies 0 of 0 covers, declared 2",
        ),
        (
            without(Some("** 1 of 2 cover properties satisfied (1 unreachable)")),
            "a::proof satisfies 1 of 2 covers (0 undetermined, 1 unreachable), declared 2",
        ),
        (
            without(Some(
                "** 1 of 2 cover properties satisfied (1 undetermined)",
            )),
            "a::proof satisfies 1 of 2 covers (1 undetermined, 0 unreachable), declared 2",
        ),
        (
            without(Some("** 3 of 3 cover properties satisfied")),
            "a::proof satisfies 3 of 3 covers, declared 2",
        ),
        (
            without(Some("** 1 of 2 cover properties satisfied")),
            "a::proof satisfies 1 of 2 covers, declared 2",
        ),
        (
            without(Some("** 2 of 3 cover properties satisfied")),
            "a::proof satisfies 2 of 3 covers, declared 2",
        ),
        (
            [base[1].clone(), base[2].clone(), base[2].clone()].to_vec(),
            "a::proof satisfies 0 of 0 covers, declared 2",
        ),
    ] {
        assert_eq!(
            judged(&harness(2, 3), &lines),
            Err(mismatch(reason)),
            "{lines:?}"
        );
    }
    let malformed = without(Some(
        "** 9999999999999999999 of 2 cover properties satisfied",
    ));
    assert_eq!(
        judged(&harness(2, 3), &malformed),
        Err(tool_failure(
            "a::proof prints a malformed cover summary line: '** 9999999999999999999 of 2 cover properties satisfied'"
        ))
    );
}
#[test]
fn a_result_without_one_successful_verdict_is_refused() {
    let base = verified(40, 2, 0);
    let failed = owned(&[&base[1], &base[2], "VERIFICATION:- FAILED"]);
    assert_eq!(
        judged(&harness(2, 3), &failed),
        Err(tool_failure(
            "a::proof prints 0 VERIFICATION:- SUCCESSFUL lines"
        ))
    );
    let twice = owned(&[&base[1], &base[2], &base[3], &base[3]]);
    assert_eq!(
        judged(&harness(2, 3), &twice),
        Err(tool_failure(
            "a::proof prints 2 VERIFICATION:- SUCCESSFUL lines"
        ))
    );
}

#[test]
fn a_result_without_one_time_line_of_its_shape_is_refused() {
    let base = verified(40, 2, 0);
    for time in [
        "Verification Time: 1.25",
        "Verification Time: 1234567890123s",
        "Verification Time: 1.s",
        "Verification Time: 1.0000000000000000000000000000001s",
    ] {
        let lines = owned(&[&base[1], &base[2], &base[3], time]);
        assert_eq!(
            judged(&harness(2, 3), &lines),
            Err(tool_failure("a::proof prints 0 Verification Time lines")),
            "{time}"
        );
    }
    let twice = owned(&[&base[1], &base[2], &base[3], &base[4], &base[4]]);
    assert_eq!(
        judged(&harness(2, 3), &twice),
        Err(tool_failure("a::proof prints 2 Verification Time lines"))
    );
}

#[test]
fn an_unreachable_count_other_than_the_declared_one_is_a_mismatch() {
    for (declared, reported) in [(0, 1), (3, 0), (3, 4)] {
        let mut lines = verified(40, 2, reported);
        lines.insert(4, "VERIFICATION:- FAILED".to_owned());
        assert_eq!(
            judged(&harness(2, declared), &lines),
            Err(mismatch(&format!(
                "a::proof reports {reported} unreachable checks, declared {declared}"
            )))
        );
    }
    assert_eq!(
        judged(&harness(2, 3), &verified(40, 2, 3))
            .unwrap()
            .unreachable,
        3
    );
}

#[test]
fn a_credited_result_is_exactly_its_five_lines() {
    let result = verified(40, 2, 0);
    for extra in [
        "** 1  of 40 failed",
        "**1 of 40 failed",
        "** 1 of 40failed",
        "VERIFICATION:- FAILED",
        "** 1 of 40 FAILED",
    ] {
        let mut lines = result.clone();
        lines.insert(4, extra.to_owned());
        assert_eq!(
            judged(&harness(2, 0), &lines),
            Err(tool_failure(&format!("a::proof prints 6 {RESULT_LINES}"))),
            "{extra}"
        );
    }
    let other = replaced(result.clone(), 0, "VERIFICATION OUTCOME:");
    assert_eq!(
        judged(&harness(2, 0), &other),
        Err(tool_failure(&format!("a::proof prints 5 {RESULT_LINES}")))
    );
    assert_eq!(judged(&harness(2, 0), &result).unwrap().checks, 40);
}

#[test]
fn an_exit_file_holds_one_to_three_digits_between_white_space() {
    for (data, code) in [
        (&b"0"[..], Some(0)),
        (b" \t007\r\n", Some(7)),
        (b"255\n\n", Some(255)),
        (b"1000", None),
        (b"", None),
        (b" \n", None),
        (b"\x0b1", None),
        (b"1 2", None),
        (b"-1", None),
        (b"\xd9\xa3", None),
    ] {
        assert_eq!(exit_status(data), code, "{data:?}");
    }
}
fn no_results() -> BTreeMap<&'static str, Vec<String>> {
    BTreeMap::new()
}

fn credited_run() -> String {
    run_text(&NAMES, &no_results(), &credited(3))
}

/// The output interleaves two thread ids, prints the results in another order than the starts, and
/// gives each harness its own declared and reported counts, so a result credited under another name
/// changes the map.
#[test]
fn a_credited_batch_gives_each_harness_result() {
    let [a, b, c] = NAMES;
    let mut expected = declaration("0.68.0");
    expected.harnesses = BTreeMap::from([
        (a.to_owned(), harness(1, 0)),
        (b.to_owned(), harness(2, 1)),
        (c.to_owned(), harness(3, 2)),
    ]);
    let reported = |thread: u64, checks: u64, covers: u64, unreachable: u64, time: &str| {
        let mut lines = vec![format!("Thread {thread}: ")];
        let result = replaced(
            verified(checks, covers, unreachable),
            4,
            &format!("Verification Time: {time}s"),
        );
        lines.extend(result.into_iter().map(|line| {
            if line.starts_with("**") {
                format!(" {line}")
            } else {
                line
            }
        }));
        lines
    };
    let mut lines = owned(&[
        VERSION,
        "CBMC 6.11.0",
        &format!("Thread 0: Checking harness {c}..."),
        &format!("Thread 1: Checking harness {a}..."),
    ]);
    lines.extend(reported(1, 40, 1, 0, "1.25"));
    lines.push(format!("Thread 1: Checking harness {b}..."));
    lines.extend(reported(0, 42, 3, 2, "3.75"));
    lines.extend(reported(1, 41, 2, 1, "2.5"));
    lines.extend(owned(&["Manual Harness Summary:", &credited(3), ""]));
    let text = lines.join("\n");
    let result = |checks, covers: u64, unreachable, seconds| HarnessResult {
        checks,
        unreachable,
        covers: Integer::from(covers),
        seconds,
    };
    assert_eq!(
        judge_batch(&expected, &Text::from(VERSION), &batch_names(), 0, &text).unwrap(),
        BTreeMap::from([
            (a.to_owned(), result(40, 1, 0, 1.25)),
            (b.to_owned(), result(41, 2, 1, 2.5)),
            (c.to_owned(), result(42, 3, 2, 3.75)),
        ])
    );
    let version = Text::from(format!("{VERSION}\u{2028}build 7").as_str());
    let names = batch_names();
    let judged = judge_batch(&declaration("0.68.0"), &version, &names, 0, &credited_run());
    assert_eq!(judged.unwrap().len(), 3);
}

/// The header is the text ahead of the first start, so a Kani line behind it counts for nothing.
#[test]
fn the_header_holds_exactly_the_identified_kani_line() {
    let run = credited_run();
    let moved = run.replacen(&format!("{VERSION}\n"), "", 1).replacen(
        "Manual Harness Summary:",
        &format!("{VERSION}\nManual Harness Summary:"),
        1,
    );
    let identified = "the identified Kani is 'Kani Rust Verifier 0.68.0 (cargo plugin)'";
    for (text, kani) in [
        (
            run.replacen(&format!("{VERSION}\n"), "", 1),
            "[]".to_owned(),
        ),
        (moved, "[]".to_owned()),
        (
            format!("  {VERSION}\n{run}"),
            format!("['{VERSION}', '{VERSION}']"),
        ),
        (
            run.replacen("0.68.0 (cargo plugin)", "0.67.0 (cargo plugin)", 1),
            "['Kani Rust Verifier 0.67.0 (cargo plugin)']".to_owned(),
        ),
    ] {
        assert_eq!(
            batch_refusal(&text, 0),
            tool_failure(&format!("the run reports Kani {kani}; {identified}")),
            "{text}"
        );
    }
}

#[test]
fn the_header_holds_exactly_the_bundled_cbmc_version() {
    let run = credited_run();
    let compared = "the cbmc arguments were compared under Kani 0.68.0 with CBMC 6.11.0";
    for (text, cbmc) in [
        (run.replacen("CBMC 6.11.0\n", "", 1), "[]"),
        (run.replacen("CBMC 6.11.0", "CBMC 6.10.0", 1), "['6.10.0']"),
        (
            run.replacen("CBMC 6.11.0", "CBMC 6.11.0\n CBMC 6.11.0", 1),
            "['6.11.0', '6.11.0']",
        ),
    ] {
        assert_eq!(
            batch_refusal(&text, 0),
            tool_failure(&format!("the run reports CBMC {cbmc}; {compared}")),
            "{text}"
        );
    }
}

#[test]
fn a_release_the_comparison_lacks_and_a_version_of_no_line_are_errors() {
    let names = batch_names();
    let run = credited_run();
    let unknown = judge_batch(
        &declaration("0.69.0"),
        &Text::from(VERSION),
        &names,
        0,
        &run,
    );
    assert!(
        matches!(&unknown, Err(Error::Key(key)) if key == "'0.69.0'"),
        "{unknown:?}"
    );
    let empty = judge_batch(&declaration("0.68.0"), &Text::new(), &names, 0, &run);
    assert!(matches!(&empty, Err(Error::Index(_))), "{empty:?}");
}

#[test]
fn the_started_and_reported_names_are_the_batch_names() {
    let run = credited_run();
    let unreported = run.replacen(
        "Thread 0: \nVERIFICATION RESULT:",
        "VERIFICATION RESULT:",
        1,
    );
    let extra = run_text(
        &["a::proof", "b::proof", "c::proof", "d::proof"],
        &no_results(),
        &credited(3),
    );
    let fewer = run_text(&NAMES[..2], &no_results(), &credited(3));
    let started_only = run.replacen(
        "Manual Harness Summary:",
        "Thread 1: Checking harness d::proof...\nManual Harness Summary:",
        1,
    );
    for (text, reason) in [
        (
            started_only,
            "the run checked 4 and reported 3 of the batch's 3 harnesses; no result for []",
        ),
        (
            unreported,
            "the run checked 3 and reported 2 of the batch's 3 harnesses; no result for ['a::proof']",
        ),
        (
            extra,
            "the run checked 4 and reported 4 of the batch's 3 harnesses; no result for []",
        ),
        (
            fewer,
            "the run checked 2 and reported 2 of the batch's 3 harnesses; no result for ['c::proof']",
        ),
    ] {
        assert_eq!(batch_refusal(&text, 0), tool_failure(reason), "{text}");
    }
}
#[test]
fn the_first_harness_refusal_in_the_order_of_names_is_returned() {
    let results = BTreeMap::from([
        (
            "a::proof",
            replaced(verified(40, 2, 0), 1, "** 0 of 0 failed"),
        ),
        (
            "c::proof",
            replaced(verified(40, 2, 0), 1, "** 1 of 40 failed"),
        ),
    ]);
    let text = run_text(&NAMES, &results, &credited(3));
    assert_eq!(
        batch_refusal(&text, 1),
        tool_failure("a::proof checked no property")
    );
    let reordered = judge_batch(
        &declaration("0.68.0"),
        &Text::from(VERSION),
        &owned(&["c::proof", "b::proof", "a::proof"]),
        1,
        &text,
    );
    assert!(
        matches!(&reordered, Err(Error::Refusal(refusal)) if *refusal == mismatch("c::proof fails 1 of 40 checks")),
        "{reordered:?}"
    );
    let mut expected = declaration("0.68.0");
    expected.harnesses.remove("b::proof");
    let undeclared = judge_batch(
        &expected,
        &Text::from(VERSION),
        &batch_names(),
        0,
        &credited_run(),
    );
    assert!(
        matches!(&undeclared, Err(Error::Key(key)) if key == "'b::proof'"),
        "{undeclared:?}"
    );
}

#[test]
fn the_run_prints_one_complete_line_for_the_batch_count() {
    let one = credited(3);
    for (complete, reason) in [
        ("", "0 Complete lines, []".to_owned()),
        (
            "Complete - 2 successfully verified harnesses, 0 failures, 2 total.",
            "1 Complete lines, ['Complete - 2 successfully verified harnesses, 0 failures, 2 total.']"
                .to_owned(),
        ),
        (
            "Complete\t- 3 successfully verified harnesses, 0 failures, 3 total.",
            "1 Complete lines, ['Complete\\t- 3 successfully verified harnesses, 0 failures, 3 total.']"
                .to_owned(),
        ),
        (
            &format!("{one}\nComplete-\nComplete - x"),
            format!("3 Complete lines, ['{one}', 'Complete-']"),
        ),
    ] {
        let text = run_text(&NAMES, &no_results(), complete);
        assert_eq!(
            batch_refusal(&text, 1),
            tool_failure(&format!(
                "the run prints {reason}; one for the batch's 3 harnesses credits"
            )),
            "{complete}"
        );
    }
    let other = run_text(&NAMES, &no_results(), &format!("{one}\nCompleted - 3"));
    assert_eq!(
        batch_refusal(&other, 0),
        tool_failure(&format!(
            "the run prints 3 lines outside its harness results, ['Manual Harness Summary:', '{one}', 'Completed - 3']; {OUTSIDE}"
        ))
    );
}

#[test]
fn a_nonzero_exit_of_a_run_whose_harnesses_credit_is_refused() {
    let trailing = format!("{}stray\n", credited_run());
    for code in [1, 101, 124, 129, 137] {
        assert_eq!(
            batch_refusal(&trailing, code),
            tool_failure(&format!("the run exited {code}"))
        );
    }
    assert!(batch(&credited_run(), 0).is_ok());
}

#[test]
fn a_credited_run_ends_with_its_summary_and_complete_line() {
    let run = credited_run();
    let complete = credited(3);
    let (body, trailer) = run.split_once("Manual Harness Summary:\n").unwrap();
    let moved = body.replacen(
        "Verification Time: 1.25s\n",
        &format!("Verification Time: 1.25s\nManual Harness Summary:\n{trailer}\n"),
        1,
    );
    let shown = |lines: &[&str]| {
        repr(&Value::Array(
            lines
                .iter()
                .map(|line| Value::String(Text::from(*line)))
                .collect(),
        ))
    };
    let long = "x".repeat(90);
    for (text, count, lines) in [
        (
            run.replacen("Manual Harness Summary:\n", "", 1),
            1,
            shown(&[&complete]),
        ),
        (
            run.replacen(
                "Manual Harness Summary:\n",
                "Manual Harness Summary:\nVerification failed for - a::proof\n",
                1,
            ),
            3,
            shown(&[
                "Manual Harness Summary:",
                "Verification failed for - a::proof",
                &complete,
            ]),
        ),
        (
            run.replacen(
                "Manual Harness Summary:\n",
                "Manual Harness Summary:\nManual Harness Summary:\n",
                1,
            ),
            3,
            shown(&[
                "Manual Harness Summary:",
                "Manual Harness Summary:",
                &complete,
            ]),
        ),
        (
            format!("{run}{long}\n"),
            3,
            shown(&["Manual Harness Summary:", &complete, &long[..80]]),
        ),
        (moved, 2, shown(&["Manual Harness Summary:", &complete])),
    ] {
        assert_eq!(
            batch_refusal(&text, 0),
            tool_failure(&format!(
                "the run prints {count} lines outside its harness results, {lines}; {OUTSIDE}"
            )),
            "{text}"
        );
    }
    assert!(batch(&format!("{run}\n\n  \n"), 0).is_ok());
}
