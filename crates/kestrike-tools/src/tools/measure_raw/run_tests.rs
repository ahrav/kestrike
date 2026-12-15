use std::fs;
use std::path::Path;

use super::*;

fn golden() -> Workload {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/measure/workload.json");
    let bytes = fs::read(&path).expect("the golden workload reads");
    Workload::read(&bytes).expect("the golden workload is taken")
}

#[test]
fn the_reserve_is_the_sum_of_its_parts_and_the_usage_text_states_it() {
    assert_eq!(OVERHEAD_S, 120);
    assert_eq!(STOP_S, 55);
    assert_eq!(RESERVE_S, 365);
    assert!(USAGE.contains("KESTRIKE_CELL_LIMIT_S of 365 or less"));
    assert!(USAGE.contains("1 to 604800 and above 365 plus the workload's timed sections"));
    assert!(USAGE.contains(
        "120 for each step's supervisor beside its limit (its probe, launch, stop\ngrace and \
         reap), 60 for the judge, 55 for one stop of a child by the command and 10 for the\n\
         record and the lines"
    ));
}

#[test]
fn the_timed_seconds_are_the_runtimes_of_the_job_file() {
    let workload = golden();
    let job = fio::job_file(&workload).expect("the golden workload fits");
    let runtimes: Vec<u64> = job
        .lines()
        .filter_map(|line| line.strip_prefix("runtime="))
        .map(|seconds| seconds.parse().expect("a runtime is a whole number"))
        .collect();
    assert_eq!(runtimes.len(), 5);
    assert_eq!(timed_s(&workload), runtimes.iter().sum::<u64>());
    assert_eq!(job.matches("stonewall=1\n").count(), 6);
}

#[test]
fn a_budget_gives_fio_the_seconds_left_less_the_reserve_and_orders_its_bounds() {
    let seconds = Duration::from_secs;
    let spent = Duration::from_millis(2_500);
    let split = budget(1_000, spent, 8).expect("the limit fits the run");
    assert_eq!(split.fio_s, 1_000 - 3 - RESERVE_S);
    assert_eq!(split.end, seconds(1_000));
    assert_eq!(split.close + seconds(CLOSE_S), split.end);
    assert_eq!(split.judge + seconds(STOP_S), split.close);
    assert_eq!(split.fio + seconds(JUDGE_S + OVERHEAD_S), split.judge);
    assert!(spent + seconds(split.fio_s + OVERHEAD_S) <= split.fio);
}

#[test]
fn a_limit_that_leaves_fio_no_second_above_the_timed_sections_is_refused() {
    let none = Duration::ZERO;
    let fits = budget(RESERVE_S + 9, none, 8).expect("one second above the timed sections");
    assert_eq!(fits.fio_s, 9);
    for (limit_s, spent, left) in [
        (RESERVE_S + 8, none, 8),
        (RESERVE_S + 9, Duration::from_millis(1), 8),
        (RESERVE_S, none, 0),
        (1, none, 0),
        (RESERVE_S + 9, Duration::from_secs(u64::MAX), 0),
    ] {
        let reason = budget(limit_s, spent, 8).expect_err("the limit is refused");
        let stated = format!(
            "KESTRIKE_CELL_LIMIT_S of {limit_s} leaves fio-run {left} s, and the workload's \
             timed sections alone take 8 s"
        );
        assert!(reason.starts_with(&stated), "{reason}");
    }
    let widest = budget(u64::MAX, none, u64::MAX - RESERVE_S).expect_err("no second is left");
    assert!(widest.contains("timed sections alone take"), "{widest}");
}
