use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::super::cell::sim::{CYCLE, RUN};
use super::held::{Asked, DEADLINE_US, History, Judged, Load, boot_us, judged, load, stated};
use super::late::{Kept, Line, Plan, Run as Held};
use super::owner::{Tenured, WINDOW_US};
use super::owner_tests::{Doubled, KEYS, Run, rig, shape, tenured_by};
use crate::bind::authority_tests::owner_setup;
use crate::storage::ReservationLimits;
use crate::storage::owner_fixture::TestPlatform;

const EACH_US: u64 = 300_000;
const FROM: u64 = 8;

fn served(plan: Plan, load_us: u64) -> (Vec<Asked>, Kept<Doubled>, Tenured) {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let limits = ReservationLimits::new(8, 2, DEADLINE_US, DEADLINE_US).unwrap();
    let started = Arc::new(AtomicBool::new(false));
    let doubled = Doubled::limited(limits);
    let mut kept = Kept::new(doubled, plan, Box::new(boot_us)).armed_by(Arc::clone(&started));
    let (requested, ended) = (AtomicBool::new(false), AtomicBool::new(false));
    let asks = Load {
        dir: &setup.state,
        run: RUN,
        cycle: CYCLE,
        largest: shape().largest().unwrap(),
        keys: KEYS,
        limit: Duration::from_secs(60),
    };
    let (tenured, asked) = std::thread::scope(|threads| {
        let caller = threads.spawn(|| {
            let (asked, short) = load(&asks, load_us, (&started, &ended));
            requested.store(true, Ordering::Release);
            assert_eq!(short, None, "the load ran its length");
            asked
        });
        let run = Run {
            requested: Some(&requested),
            stops_at_open: false,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut kept, &setup, run);
        ended.store(true, Ordering::Release);
        (tenured, caller.join().unwrap())
    });
    (asked, kept, tenured)
}

/// An owner completion gap longer than half the `Report` deadline can change the request history the plan produces.
fn stood_still(away: &[(u64, u64)]) -> bool {
    away.iter()
        .any(|(left, back)| back - left > DEADLINE_US / 2)
}

fn came_about(history: History, judged: &Judged) -> bool {
    let back = judged.first_timely_behind.map(|(.., handed)| handed);
    let ahead = back.is_some_and(|back| back < judged.end_us);
    match history {
        History::One => ahead && judged.late.len() == 1,
        History::Short => ahead,
        History::Past => back.is_some() && !ahead && judged.first_behind.is_some(),
    }
}

const RUNS: u32 = 8;

fn history(history: History, run: Held, load_us: u64) -> (Judged, String) {
    let plan = Plan::new(FROM, EACH_US, run).unwrap();
    let judged = (1..=RUNS).find_map(|at| {
        let (asked, kept, tenured) = served(plan, load_us);
        let (lines, away) = (kept.lines(), kept.away());
        let judged = judged(history, (&asked, &away), &lines, (WINDOW_US, DEADLINE_US));
        let came = judged
            .as_ref()
            .is_ok_and(|judged| came_about(history, judged));
        if !came && stood_still(&away) && at < RUNS {
            return None;
        }
        let judged = judged.unwrap_or_else(|why| panic!("{why}: {lines:?} {tenured:?}"));
        let text = format!(
            "{}{} requests, away {away:?}, {tenured:?}, run {at}",
            stated(&judged, &lines, DEADLINE_US),
            asked.len()
        );
        Some((judged, text))
    });
    judged.expect("the last run is judged")
}

#[test]
fn one_report_held_past_its_deadline_refuses_and_keeps_no_request() {
    let (judged, text) = history(History::One, Held::One, 3_000_000);
    assert!(
        judged.findings.is_empty(),
        "an owner that closes its window on one late Report fails here: {text}"
    );
    assert_eq!(judged.late.len(), 1, "{text}");
    assert_eq!(judged.first_refusal, None, "{text}");
}

#[test]
fn a_run_of_late_reports_that_ends_before_the_window_s_end_refuses_and_keeps_no_request() {
    let (judged, text) = history(History::Short, Held::Until(9_500_000), 12_500_000);
    assert!(
        judged.findings.is_empty(),
        "an owner whose window is 9 s fails here: {text}"
    );
    assert!(judged.late.len() > 1, "{text}");
    let (_, _, delivered) = judged.first_timely_behind.expect(&text);
    assert!(
        delivered >= judged.last_timely_before_us + 9_500_000,
        "{text}"
    );
    assert_eq!(judged.first_refusal, None, "{text}");
}

#[test]
fn a_run_of_late_reports_past_the_window_s_end_admits_nothing_there_and_serves_again_on_a_report_in_time()
 {
    let (judged, text) = history(History::Past, Held::Until(13_000_000), 16_000_000);
    assert!(
        judged.findings.is_empty(),
        "an owner that renews its window on a late Report fails here: {text}"
    );
    let (number, _, delivered) = judged.first_timely_behind.expect(&text);
    assert!(delivered >= judged.end_us + 2_900_000, "{text}");
    assert!(judged.late.contains(&(number - 1)), "{text}");
    assert!(judged.last_admission.is_some(), "{text}");
    let (_, first) = judged.first_behind.expect(&text);
    assert!(first > delivered, "{text}");
}

const WINDOW: u64 = 10_000_000;
const DEADLINE: u64 = 100_000;

fn report(number: u64, submitted: u64, delivered: u64) -> Line {
    Line {
        number,
        submitted_us: Some(submitted),
        release_us: (delivered - submitted > DEADLINE).then_some(delivered),
        ended_us: Some(submitted + 500),
        handed_us: Some(delivered),
        handed: true,
    }
}

fn asked(submitted: u64, answered: u64, answer: &str) -> Asked {
    Asked {
        op: "get",
        key: 3,
        submitted_us: submitted,
        answered_us: answered,
        unplaced_us: 0,
        answer: answer.to_owned(),
        status: None,
    }
}

fn past() -> (Vec<Line>, Vec<Asked>) {
    let lines = vec![
        report(1, 0, 1_000),
        report(2, 100_000, 400_000),
        report(3, 9_800_000, 10_100_000),
        report(4, 13_000_000, 13_001_000),
    ];
    let requests = vec![
        asked(9_999_000, 9_999_500, "hit"),
        asked(9_999_600, 13_001_200, "hit"),
        asked(13_001_300, 13_001_600, "acked"),
    ];
    (lines, requests)
}

fn findings(history: History, lines: &[Line], requests: &[Asked]) -> Vec<String> {
    let judged = judged(history, (requests, &[]), lines, (WINDOW, DEADLINE)).unwrap();
    (judged.findings.iter())
        .map(|finding| finding.split(':').next().unwrap().to_owned())
        .collect()
}

#[test]
fn the_judge_of_a_history_past_the_end_finds_an_admission_between_the_computed_end_and_the_return()
{
    let (lines, requests) = past();
    let held = judged(History::Past, (&requests, &[]), &lines, (WINDOW, DEADLINE)).unwrap();
    assert_eq!(held.findings, Vec::<String>::new());
    assert_eq!((held.last_timely_before_us, held.end_us), (0, 10_000_000));
    assert_eq!(held.late, [2, 3]);
    assert_eq!(held.first_timely_behind, Some((4, 13_000_000, 13_001_000)));
    assert_eq!(held.first_refusal, None);
    assert_eq!(held.last_admission, Some((9_999_000, 9_999_500)));
    assert_eq!(held.first_behind, Some((9_999_600, 13_001_200)));
    let behind = "admitted behind the computed end";
    for planted in [
        asked(10_050_000, 10_050_300, "hit"),
        asked(9_999_600, 10_100_500, "hit"),
    ] {
        let mut requests = requests.clone();
        requests.insert(1, planted);
        assert_eq!(
            findings(History::Past, &lines, &requests),
            [behind],
            "a judge that counts the window from the first late Report ends it at 10,100,000"
        );
    }
    let mut early = requests.clone();
    early.insert(0, asked(9_000_000, 9_000_300, "error"));
    let refused = "refused while the window stood";
    assert_eq!(findings(History::Past, &lines, &early), [refused]);
    let mut slow = requests.clone();
    slow[2] = asked(13_001_300, 13_200_000, "acked");
    let kept = "kept longer than the Report deadline while the window stood";
    assert_eq!(findings(History::Past, &lines, &slow), [kept]);
    let short = &lines[..3];
    let none = "no Report in time follows the late ones";
    assert_eq!(findings(History::Past, short, &requests[..1]), [none]);
}

#[test]
fn the_judge_of_a_run_that_ends_ahead_of_the_end_finds_a_request_kept_and_a_request_refused() {
    let lines = [
        report(1, 0, 1_000),
        report(2, 100_000, 400_000),
        report(3, 9_450_000, 9_500_000),
    ];
    let served = [
        asked(8_999_000, 8_999_400, "hit"),
        asked(9_500_200, 9_500_600, "miss"),
    ];
    assert_eq!(
        findings(History::Short, &lines, &served),
        Vec::<String>::new()
    );
    let kept = [served[0].clone(), asked(9_000_000, 9_500_100, "hit")];
    let why = "kept longer than the Report deadline while the window stood";
    assert_eq!(findings(History::Short, &lines, &kept), [why]);
    let refused = [asked(9_000_000, 9_000_300, "error")];
    let why = "refused while the window stood";
    assert_eq!(findings(History::Short, &lines, &refused), [why]);
    let two = "2 Reports are late, where the history holds one";
    let late = [
        lines[0],
        lines[1],
        report(3, 500_000, 800_000),
        report(4, 900_000, 901_000),
    ];
    assert_eq!(findings(History::One, &late, &served[..1]), [two]);
    let past = "Report 3 in time reached the owner at 9500000, ahead of the computed end 10000000";
    assert_eq!(
        findings(History::Past, &lines, &served[..1]),
        [past, "no request is admitted behind the return"]
    );
    let early = [report(1, 0, 1_000), report(2, 100_000, 150_000)];
    let none = judged(History::One, (&served, &[]), &early, (WINDOW, DEADLINE));
    assert_eq!(none.unwrap_err(), "the record holds no late Report");
}

#[test]
fn a_planned_release_and_a_handing_at_an_unread_time_are_no_late_report() {
    let prompt = [asked(600_000, 600_400, "hit")];
    let planned = Line {
        release_us: Some(400_000),
        ended_us: Some(100_500),
        handed_us: None,
        handed: false,
        ..report(8, 100_000, 100_500)
    };
    let unread = Line {
        handed: true,
        ..planned
    };
    let (ahead, behind) = (report(7, 0, 1_000), report(9, 500_000, 501_000));
    for line in [planned, unread] {
        let lines = [ahead, line, behind];
        let none = judged(History::One, (&prompt, &[]), &lines, (WINDOW, DEADLINE));
        assert_eq!(
            none.unwrap_err(),
            "the record holds no late Report",
            "{line:?}"
        );
    }
    let late = report(9, 500_000, 800_000);
    let back = report(10, 900_000, 901_000);
    let prompt = [asked(902_000, 902_400, "hit")];
    let why = "Report 8 was held for its plan and never reached the owner";
    let lines = [ahead, planned, late, back];
    assert_eq!(findings(History::One, &lines, &prompt), [why]);
    let why = "Report 8 reached the owner at an unread time, so no reading shows the window's end";
    for lines in [
        [ahead, unread, late, back],
        [ahead, late, unread, back],
        [ahead, late, back, unread],
    ] {
        assert_eq!(findings(History::One, &lines, &prompt), [why], "{lines:?}");
    }
    let unstated = Line {
        submitted_us: None,
        ..report(8, 100_000, 100_500)
    };
    let lines = [ahead, unstated, late, back];
    assert_eq!(findings(History::One, &lines, &prompt), [why]);
}

#[test]
fn a_report_that_never_came_gives_the_window_no_later_end() {
    let never = Line {
        ended_us: None,
        handed_us: None,
        handed: false,
        ..report(7, 100_000, 100_500)
    };
    let late = report(8, 200_000, 500_000);
    let back = report(9, 13_200_000, 13_201_000);
    let lines = [report(6, 0, 1_000), never, late, back];
    let served = asked(13_201_300, 13_201_600, "hit");
    let behind = asked(10_050_000, 10_051_000, "hit");
    let requests = [behind, served.clone()];
    let held = judged(History::Past, (&requests, &[]), &lines, (WINDOW, DEADLINE)).unwrap();
    assert_eq!((held.last_timely_before_us, held.end_us), (0, 10_000_000));
    assert_eq!(
        findings(History::Past, &lines, &requests),
        ["admitted behind the computed end"],
        "a judge that counts from the submission of Report 7 ends the window at 10,100,000"
    );
    assert_eq!(
        findings(History::Past, &lines, &[served]),
        Vec::<String>::new()
    );
}

#[test]
fn the_judge_leaves_out_of_a_request_s_time_the_stretches_in_which_the_owner_picks_no_completion() {
    let (lines, mut requests) = past();
    requests[1].answered_us = 13_199_000;
    requests[2] = asked(13_199_300, 13_398_300, "acked");
    let found = |away: &[(u64, u64)]| {
        judged(History::Past, (&requests, away), &lines, (WINDOW, DEADLINE))
            .unwrap()
            .findings
            .len()
    };
    assert_eq!(found(&[]), 2, "both answers come 198 and 199 ms late");
    let first = (12_990_000, 13_099_000);
    assert_eq!(
        found(&[first]),
        1,
        "98 ms of the first answer's 198 lie in it"
    );
    assert_eq!(found(&[first, (13_200_000, 13_299_300)]), 0);
    assert_eq!(
        found(&[first, (13_200_000, 13_298_299)]),
        1,
        "a judge that takes any absence for the whole wait finds nothing here"
    );
    let (lines, mut requests) = past();
    requests.insert(1, asked(9_999_600, 10_100_500, "hit"));
    for (back, count) in [(10_080_500, 0), (10_080_499, 1)] {
        let away = [(9_990_000, back)];
        let judged = judged(
            History::Past,
            (&requests, &away),
            &lines,
            (WINDOW, DEADLINE),
        );
        assert_eq!(judged.unwrap().findings.len(), count, "back at {back}");
    }
}

#[test]
fn the_judge_leaves_out_of_a_request_s_time_the_caller_s_own_wait_for_a_processor() {
    let (lines, requests) = past();
    let found = |behind: Asked, away: &[(u64, u64)]| {
        let mut requests = requests.clone();
        requests[2] = behind;
        let judged = judged(History::Past, (&requests, away), &lines, (WINDOW, DEADLINE));
        judged.unwrap().findings.len()
    };
    let kept = |us: u64, unplaced_us: u64| Asked {
        unplaced_us,
        ..asked(13_001_300, 13_001_300 + us, "acked")
    };
    assert_eq!(found(kept(199_000, 0), &[]), 1);
    assert_eq!(found(kept(199_000, 99_000), &[]), 0);
    assert_eq!(found(kept(199_000, 98_999), &[]), 1);
    let both = [(13_126_300, 13_251_300)];
    assert_eq!(
        found(kept(250_000, 125_000), &both),
        1,
        "a judge that takes one stretch off twice finds nothing here"
    );
}
