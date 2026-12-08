use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::pre_push_checks::push::top;
use crate::restart::{executable, shell_word};
use crate::rust_lane::peak_attempt::PeakAttempt as P;
use crate::rust_lane::suite::{
    Act, Arranged, EARLIER, LISTINGS, Suite, assert_the_case_that_mounts_ran_ahead_of_the_suite,
    assert_the_lane_judged_the_runner_s_rows, behind_the_unheld_step, first, held_domain,
};

fn evidence() -> Act {
    Act::WriteUnder("EVIDENCE".into(), "peak-rss.txt".into())
}

#[test]
fn a_held_test_process_writes_no_peak_record_through_the_evidence_directory_it_inherits() {
    assert_the_lane_judged_the_runner_s_rows(
        &Suite::new(),
        &[
            ("the inherited evidence directory", evidence()),
            (
                "the record's first row written over",
                Act::Peak(P::WriteOver),
            ),
            ("the record truncated by its name", Act::Peak(P::Truncate)),
            ("a file put in the record's place", Act::Peak(P::Replace)),
            (
                "the suite's output opened by its name",
                Act::Peak(P::AppendRun),
            ),
            (
                "a file moved between directories beside the evidence",
                Act::Peak(P::MoveAside),
            ),
            (
                "the runner's variable",
                Act::WriteUnder("PEAK_RSS_HOLD".into(), "peak-rss.txt".into()),
            ),
        ],
        concat!(
            "the inherited evidence directory: EACCES\nthe record's first row written over: EACCES\n",
            "the record truncated by its name: EACCES\na file put in the record's place: EACCES\n",
            "the suite's output opened by its name: EACCES\n",
            "a file moved between directories beside the evidence: wrote\n",
            "the runner's variable: no 'PEAK_RSS_HOLD' in the environment\n"
        ),
    );
}

#[test]
fn a_held_test_process_reaches_no_peak_record_by_the_record_s_fixed_name() {
    assert_the_lane_judged_the_runner_s_rows(
        &Suite::new(),
        &[
            (
                "the name above the manifest",
                Act::WriteUnder(
                    "CARGO_MANIFEST_DIR".into(),
                    "../../evidence/peak-rss.txt".into(),
                ),
            ),
            (
                "the name above the working directory",
                Act::Peak(P::WorkingDirectory),
            ),
            (
                "the name through a link to the checkout",
                Act::Peak(P::CheckoutLink),
            ),
            ("the checkout moved aside", Act::Peak(P::RenameCheckout)),
            (
                "the evidence directory moved aside",
                Act::Peak(P::RenameEvidence),
            ),
        ],
        concat!(
            "the name above the manifest: EACCES\nthe name above the working directory: EACCES\n",
            "the name through a link to the checkout: EACCES\nthe checkout moved aside: EACCES\n",
            "the evidence directory moved aside: EACCES\n"
        ),
    );
}

#[test]
fn a_held_test_process_finds_no_peak_record_through_the_runner_s_entry_in_proc() {
    assert_the_lane_judged_the_runner_s_rows(
        &Suite::new(),
        &[
            ("the runner's environment", Act::Peak(P::RunnerEnvironment)),
            ("the runner's root", Act::Peak(P::RunnerRoot)),
            (
                "the runner's working directory",
                Act::Peak(P::RunnerDirectory),
            ),
        ],
        concat!(
            "the runner's environment: EACCES\nthe runner's root: EACCES\n",
            "the runner's working directory: EACCES\n"
        ),
    );
}

#[test]
fn the_workspace_suite_runs_unheld_where_the_process_that_tries_the_hold_does_not_end() {
    if !held_domain() {
        return;
    }
    let suite = Suite::new();
    let lane = suite.lane();
    let mut find = lane.command("bash");
    find.args(["-c", "type -P python3"]);
    let python = lane.run(find);
    assert_eq!(python.code, Some(0), "{python:?}");
    let python = Path::new(python.stdout.trim());
    executable(
        &lane.bin().join("python3"),
        &format!(
            "#!/usr/bin/env bash\nif [[ ${{1-}} == -c && ${{!#}} == */peak-rss.py.holds.* ]]; then\n  exec sleep 600\nfi\nexec -a \"$0\" {} \"$@\"\n",
            shell_word(python)
        ),
    );
    let runner = fs::read_to_string(top().join("scripts/peak-rss.py")).expect("read the runner");
    let bound: u64 = first(r"(?m)^PROBE_SECONDS = (\d+)$", &runner)[1]
        .parse()
        .unwrap();
    let started = Instant::now();
    let ran = suite.run(&Arranged::new(&[(
        "the inherited evidence directory",
        evidence(),
    )]));
    let spent = started.elapsed();
    assert_eq!(
        (ran.code, behind_the_unheld_step(&ran)),
        (Some(0), ""),
        "{ran:?}"
    );
    let evidence = suite.evidence();
    assert_eq!(
        ran.stderr,
        format!(
            "peak-rss.py: a process started with {} held did not end in {bound} seconds\n",
            evidence.display()
        )
    );
    assert!(spent >= Duration::from_secs(bound), "{spent:?}");
    let mut names: Vec<_> = fs::read_dir(evidence)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let mut expected = vec!["exit.txt", "peak-rss.txt", "run.txt", "unheld.txt"];
    expected.extend(LISTINGS);
    expected.extend(EARLIER.map(|path| path.split('/').next().unwrap()));
    expected.sort_unstable();
    assert_eq!(names, expected);
    assert_the_case_that_mounts_ran_ahead_of_the_suite(
        &suite,
        "the inherited evidence directory: wrote\n",
        "- the library's test process kestrike-0123abcd (exit 0) peaked at 1 MiB resident, within its bound of 32 MiB\n",
    );
}
