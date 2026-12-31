//! Output from `b` separates its name from its `ok` in `RUN`.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::recorded;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::selector::{Error, Identity, Reported, judge_run, parse_summaries, read};
use crate::text::Text;

const RUN: &str = concat!(
    "     Running unittests src/lib.rs (target/debug/deps/noisy-0123456789abcdef)\n",
    "warning: `--logfile` is deprecated\n",
    "running 4 tests\n",
    "test a ... ok\n",
    "test b ... outerrok\n",
    "test c ... ok\n",
    "test d ... ignored\n",
    "\n",
    "test result: ok. 3 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s\n",
);

const WHOLE: &str = "ok a\nok b\nok c\nignored d\n";

fn names(listed: &[&str]) -> BTreeSet<String> {
    listed.iter().map(|name| (*name).to_owned()).collect()
}

/// A refusal's reason names the scratch directory as `DIR`.
fn judged(files: &[(&str, &str)], records: bool, own: bool) -> Result<Value, (i32, String)> {
    judged_run(RUN, files, records, own)
}

fn judged_run(
    run: &str,
    files: &[(&str, &str)],
    records: bool,
    own: bool,
) -> Result<Value, (i32, String)> {
    let scratch = Scratch::new("outcomes");
    for (name, text) in files {
        fs::write(scratch.0.join(name), text).expect("the record is written");
    }
    let Ok(Value::Object(report)) =
        json::parse(r#"{"noisy": {"listed": 4, "runnable": 3, "declared_ignored": 1}}"#)
    else {
        panic!("the report is an object");
    };
    let identity = Identity {
        runnable: names(&["a", "b", "c"]),
        ignored: names(&["d"]),
    };
    let identities = vec![("noisy".to_owned(), identity)];
    let mut summaries = parse_summaries(&Text::from(run)).expect("the run's text parses");
    let told = |error: Error| match error {
        Error::Refused(refusal) => {
            let directory = scratch.0.display().to_string();
            let reason = refusal.reason().to_string().replace(&directory, "DIR");
            (refusal.code(), reason)
        }
        Error::Fault(words) => panic!("a fault: {words}"),
    };
    let mut report: Object = report;
    if records {
        let inputs = |path: &Path| read(path).map(Cow::Owned);
        let own = |target: &str| own && target == "noisy";
        let unread = recorded(&Text::from(run), &mut summaries, &own, &scratch.0, &inputs);
        for (target, unread) in unread.map_err(told)? {
            let Some(Value::Object(counts)) = report.get_mut(&target) else {
                panic!("the report holds {target}");
            };
            counts.insert("unread_lines", Value::Integer(Integer::from(unread)));
        }
    }
    let zero = Integer::from(0u64);
    judge_run(report, &identities, &summaries, &zero, true)
        .map(Value::Object)
        .map_err(|Reported { error, .. }| told(error))
}

fn record(text: &str) -> Vec<(&'static str, &str)> {
    vec![("noisy-0123456789abcdef.7.outcomes", text)]
}

/// The program's name is read behind the source's, which can hold a parenthesis.
#[test]
fn a_source_named_with_a_parenthesis_leaves_its_program_s_record_to_be_found() {
    let run = RUN.replace("unittests src/lib.rs (target/debug/deps/", "(case).rs (");
    assert_ne!(run, RUN);
    let judged = judged_run(&run, &record(WHOLE), true, false);
    assert!(judged.is_ok(), "{judged:?}");
}

/// A header with a name in parentheses asks for a record of that name whatever word it opens with, so a
/// line that no program prints leaves no program out of the judgment.
#[test]
fn a_doc_tests_line_with_a_parenthesized_name_is_refused_for_the_record_it_lacks() {
    let run = format!("{RUN}   Doc-tests (extra)\n");
    let reason = "doc:(extra): the program extra has no record in DIR";
    assert_eq!(
        judged_run(&run, &record(WHOLE), true, false),
        Err((4, reason.to_owned()))
    );
}

/// The text alone loses the outcome of `b`, so the run judge refuses the count. The judge counts `b`
/// from the record and reports one unread line.
#[test]
fn a_run_whose_text_breaks_an_outcome_line_is_credited_on_its_record() {
    assert_eq!(
        judged(&[], false, false),
        Err((
            4,
            "noisy reports 2 executed outcomes for a summary of 3".to_owned()
        ))
    );
    let report = judged(&record(WHOLE), true, false).expect("the record credits the run");
    let expected = concat!(
        r#"{"noisy": {"listed": 4, "runnable": 3, "declared_ignored": 1, "unread_lines": 1, "#,
        r#""executed": 3, "failed": 0, "observed_ignored": 1, "filtered": 0}}"#
    );
    assert_eq!(
        report,
        json::parse(expected).expect("the expected report is JSON")
    );
    for ignored in ["ignored: needs a device d", "ignored:  d"] {
        let reasoned = format!("ok a\nok b\nok c\n{ignored}\n");
        assert!(
            judged(&record(&reasoned), true, false).is_ok(),
            "{ignored:?}"
        );
    }
}

/// Each row is a directory that the judge refuses with code 4 and the row's reason.
#[test]
fn each_fault_of_the_records_refuses_the_run_with_the_file_and_the_program() {
    let twice = [
        ("noisy-0123456789abcdef.7.outcomes", WHOLE),
        ("noisy-0123456789abcdef.8.outcomes", WHOLE),
    ];
    let stray = [
        ("noisy-0123456789abcdef.7.outcomes", WHOLE),
        ("other-00ff.1.outcomes", "ok a\n"),
    ];
    let unnamed = [("noisy-0123456789abcdef.outcomes", WHOLE)];
    let rows: [(&[(&str, &str)], &str); 13] = [
        (
            &[],
            "noisy: the program noisy-0123456789abcdef has no record in DIR",
        ),
        (
            &twice,
            "noisy: the program noisy-0123456789abcdef has 2 records, \
             noisy-0123456789abcdef.7.outcomes and noisy-0123456789abcdef.8.outcomes in DIR",
        ),
        (
            &stray,
            "the record other-00ff.1.outcomes in DIR names the program other-00ff, which no \
             `Running` line of the run starts with libtest's harness",
        ),
        (
            &record("ok a\nok c\nignored d\n"),
            "noisy reports 2 executed outcomes for a summary of 3; its record lacks ['b']",
        ),
        (
            &record("ok a\nok b\nok b\nok c\nignored d\n"),
            "the record noisy-0123456789abcdef.7.outcomes holds the outcome of b twice",
        ),
        (
            &record("ok a\nfailed b\nok c\nignored d\n"),
            "noisy reports failed outcomes ['b']",
        ),
        (
            &record("ok a\nfailed: it did not panic b\nok c\nignored d\n"),
            "noisy reports failed outcomes ['b']",
        ),
        (
            &record("ok a\nok b\nok z\nignored d\n"),
            "noisy executed tests outside the listing ['z']",
        ),
        (
            &record("ok a\nok b\nok c\nignored d"),
            "the record noisy-0123456789abcdef.7.outcomes ends without a line feed",
        ),
        (
            &record("ok a\nok b\nok c <0.01s>\nignored d\n"),
            "the record noisy-0123456789abcdef.7.outcomes holds a line that is no outcome: \
             'ok c <0.01s>'",
        ),
        (
            &record("ok a\nfailed: b\nok c\nignored d\n"),
            "the record noisy-0123456789abcdef.7.outcomes holds a line that is no outcome: \
             'failed: b'",
        ),
        (
            &record("ok a\nok b\nok c\nignored: d\n"),
            "the record noisy-0123456789abcdef.7.outcomes holds a line that is no outcome: \
             'ignored: d'",
        ),
        (
            &unnamed,
            "the entry 'noisy-0123456789abcdef.outcomes' of DIR has no record's name",
        ),
    ];
    for (files, reason) in rows {
        assert_eq!(
            judged(files, true, false),
            Err((4, reason.to_owned())),
            "{files:?}"
        );
    }
}

/// The run's text holds two headers of one target and one summary, and each of the two programs left a
/// record. The judge refuses the run with both programs named, in the order of their headers, whichever
/// record holds a `failed` line and where neither does.
#[test]
fn two_programs_of_one_target_refuse_the_run_whatever_their_records_hold() {
    const SECOND: &str =
        "     Running unittests src/lib.rs (target/debug/deps/noisy-fedcba9876543210)\n";
    let failed = "ok a\nfailed b\nok c\nignored d\n";
    let [first, second] = ["noisy-0123456789abcdef", "noisy-fedcba9876543210"];
    for (run, order) in [
        (format!("{SECOND}{RUN}"), [second, first]),
        (format!("{RUN}{SECOND}"), [first, second]),
    ] {
        for held in [[failed, WHOLE], [WHOLE, failed], [WHOLE, WHOLE]] {
            let files = [
                ("noisy-0123456789abcdef.7.outcomes", held[0]),
                ("noisy-fedcba9876543210.8.outcomes", held[1]),
            ];
            let reason = format!(
                "noisy: the programs {} and {} are both started for one target",
                order[0], order[1]
            );
            assert_eq!(judged_run(&run, &files, true, false), Err((4, reason)));
        }
    }
}

/// A program whose `Running` line stands in the text with no summary behind it can leave a record. The
/// judge refuses the run on that record's `failed` line, and the summaries alone name no such target.
#[test]
fn a_failed_outcome_of_a_target_without_a_summary_refuses_the_run() {
    let run = format!("     Running tests/other.rs (target/debug/deps/other-00ff)\n{RUN}");
    let files = [
        ("noisy-0123456789abcdef.7.outcomes", WHOLE),
        ("other-00ff.1.outcomes", "ok y\nfailed z\n"),
    ];
    let reason = "other reports failed outcomes ['z'] and produced no summary";
    assert_eq!(
        judged_run(&run, &files, true, false),
        Err((4, reason.to_owned()))
    );
}

/// The judge reads outcomes from the run text for a target with its own harness.
#[test]
fn a_target_with_a_harness_of_its_own_is_judged_on_its_text() {
    assert_eq!(
        judged(&[], true, true),
        Err((
            4,
            "noisy reports 2 executed outcomes for a summary of 3".to_owned()
        ))
    );
    let reason = "the record noisy-0123456789abcdef.7.outcomes in DIR names the program \
                  noisy-0123456789abcdef, which no `Running` line of the run starts with \
                  libtest's harness";
    assert_eq!(
        judged(&record(WHOLE), true, true),
        Err((4, reason.to_owned()))
    );
}
