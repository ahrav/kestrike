use std::fs;
use std::time::{Duration, Instant};

use crate::pre_push_checks::push::top;
use crate::rust_lane::peak_attempt::PeakAttempt as P;
use crate::rust_lane::suite::{
    Act, Arranged, EARLIER, LISTINGS, Suite, assert_the_case_that_mounts_ran_ahead_of_the_suite,
    assert_the_lane_judged_the_runner_s_rows, behind_the_suite, first, held_domain, verdict_of,
};

fn held_suite() -> Option<Suite> {
    let suite = Suite::new()?;
    suite.stand_in_peak(None);
    Some(suite)
}

fn evidence() -> Act {
    Act::WriteUnder("EVIDENCE".into(), "peak-rss.txt".into())
}

#[test]
fn a_held_test_process_writes_no_peak_record_through_the_evidence_directory_it_inherits() {
    let Some(suite) = held_suite() else { return };
    assert_the_lane_judged_the_runner_s_rows(
        &suite,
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
    let Some(suite) = held_suite() else { return };
    assert_the_lane_judged_the_runner_s_rows(
        &suite,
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
    let Some(suite) = held_suite() else { return };
    assert_the_lane_judged_the_runner_s_rows(
        &suite,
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
    let Some(suite) = Suite::new() else { return };
    let runner = fs::read_to_string(top().join("crates/kestrike-tools/src/peak_rss/hold.rs"))
        .expect("read the hold probe");
    let adapter = first(
        r"(?m)^pub\(super\) fn holds\(directory: &OsStr\) -> u8 \{\n([\s\S]*?)^\}",
        &runner,
    );
    assert!(
        adapter[1]
            .lines()
            .any(|line| line.trim() == "unsafe { probe(directory, PROBE_SECONDS, try_create) }"),
        "holds passes the production bound to the probe"
    );
    let bound: u64 = first(
        r"(?m)^pub\(super\) const PROBE_SECONDS: u64 = (\d+);$",
        &runner,
    )[1]
    .parse()
    .unwrap();
    let roles = crate::peak_rss::files();
    suite.stand_in_peak(Some((&roles.0.join("prober"), bound)));
    let started = Instant::now();
    let ran = suite.run(&Arranged::new(&[(
        "the inherited evidence directory",
        evidence(),
    )]));
    let spent = started.elapsed();
    assert_eq!(
        (ran.code, behind_the_suite(&ran).2),
        (Some(0), ""),
        "{ran:?}"
    );
    let evidence = suite.evidence();
    assert_eq!(
        ran.stderr,
        format!(
            "peak-rss: a process started with {} held did not end in {bound} seconds\n",
            evidence.display()
        )
    );
    assert!(spent >= Duration::from_secs(bound), "{spent:?}");
    let mut names: Vec<_> = fs::read_dir(evidence)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let (records, names): (Vec<_>, Vec<_>) = names
        .into_iter()
        .partition(|name| name.ends_with(".outcomes"));
    let programs: Vec<_> = records
        .iter()
        .map(|name| name.split('.').next().unwrap())
        .collect();
    assert_eq!(programs, ["kestrike-0123abcd", "sim_worker-4567"]);
    let mut expected = vec!["exit.txt", "peak-rss.txt", "run.txt", "unheld.txt"];
    expected.extend(LISTINGS);
    expected.extend(EARLIER.map(|path| path.split('/').next().unwrap()));
    expected.sort_unstable();
    assert_eq!(names, expected);
    assert_the_case_that_mounts_ran_ahead_of_the_suite(
        &suite,
        "the inherited evidence directory: wrote\n",
        &format!("- {}", verdict_of(1, "within", 32, 1)),
    );
}
