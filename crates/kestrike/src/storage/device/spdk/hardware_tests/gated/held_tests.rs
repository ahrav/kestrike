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

fn late_right_ahead(judged: &Judged, lines: &[Line], deadline_us: u64) -> bool {
    let late = |line: &Line| judged.late.contains(&line.number);
    let in_time = |line: &Line| {
        let read = line.submitted_us.zip(line.handed_us);
        read.is_some_and(|(submitted, handed)| handed.saturating_sub(submitted) <= deadline_us)
    };
    let behind = lines.iter().skip_while(|line| !late(line));
    let mut pairs = behind.clone().zip(behind.skip(1));
    pairs
        .find(|(_, next)| in_time(next))
        .is_some_and(|(ahead, _)| late(ahead))
}

const RUNS: u32 = 8;

fn history(history: History, run: Held, load_us: u64) -> (Judged, Vec<Line>, String) {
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
        Some((judged, lines, text))
    });
    judged.expect("the last run is judged")
}

#[test]
fn one_report_held_past_its_deadline_refuses_and_keeps_no_request() {
    let (judged, _, text) = history(History::One, Held::One, 3_000_000);
    assert!(
        judged.findings.is_empty(),
        "an owner that closes its window on one late Report fails here: {text}"
    );
    assert_eq!(judged.late.len(), 1, "{text}");
    assert_eq!(judged.first_refusal, None, "{text}");
}

#[test]
fn a_run_of_late_reports_that_ends_before_the_window_s_end_refuses_and_keeps_no_request() {
    let (judged, _, text) = history(History::Short, Held::Until(9_500_000), 12_500_000);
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
    let (judged, lines, text) = history(History::Past, Held::Until(13_000_000), 16_000_000);
    assert!(
        judged.findings.is_empty(),
        "an owner that renews its window on a late Report fails here: {text}"
    );
    let (_, _, delivered) = judged.first_timely_behind.expect(&text);
    assert!(delivered >= judged.end_us + 2_900_000, "{text}");
    assert!(late_right_ahead(&judged, &lines, DEADLINE_US), "{text}");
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
        op: match answer {
            "acked" => "fill",
            _ => "get",
        },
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
    let uncovered = "admitted where no Report can have given a window";
    for planted in [
        asked(10_050_000, 10_050_300, "hit"),
        asked(9_999_600, 10_100_500, "hit"),
    ] {
        let mut requests = requests.clone();
        requests.insert(1, planted);
        assert_eq!(
            findings(History::Past, &lines, &requests),
            [uncovered],
            "a judge that counts the window from the first late Report ends it at 10,100,000"
        );
    }
    let mut again = lines.clone();
    again.push(report(5, 13_100_000, 13_400_000));
    let mut stale = requests.clone();
    stale.push(asked(23_050_000, 23_050_300, "hit"));
    assert_eq!(
        findings(History::Past, &again, &stale),
        [uncovered],
        "the window of the Report in time behind the late ones ends at 23,000,000"
    );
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
    let why = "Report 8 reached the owner at an unread time, and its bounds do not exclude a delivery in time";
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
        ["admitted where no Report can have given a window"],
        "a judge that counts from the submission of Report 7 ends the window at 10,100,000"
    );
    assert_eq!(
        findings(History::Past, &lines, &[served]),
        Vec::<String>::new()
    );
}

/// The window of Report 1 ends at 10,000 ms, and Report 3 is submitted at 10,200. A hit at 10,150 stands in the gap, where
/// Report 4 is the first late one and Report 3 the last in time ahead of it. Report 2 cannot cover it: with an unread push
/// its window ends at 10,100 at the latest, and it can cover a hit at 10,050. A judge that looks behind the computed end
/// alone, which Report 3 puts at 20,200, finds nothing in the gap.
#[test]
fn a_hit_in_a_gap_ahead_of_the_last_report_in_time_is_found_where_no_earlier_report_can_cover_it() {
    let unread = Line {
        handed_us: None,
        ..report(2, 100_000, 100_500)
    };
    let late_at = "Report 2 reached the owner at an unread time, and its bounds do not exclude a delivery in time";
    let uncovered = "admitted where no Report can have given a window";
    let prompt = asked(23_202_000, 23_202_300, "hit");
    for (second, hit, found) in [
        (unread, 10_150_000, vec![late_at, uncovered]),
        (unread, 10_050_000, vec![late_at]),
        (report(2, 100_000, 101_000), 10_150_000, vec![uncovered]),
        (report(2, 100_000, 101_000), 10_050_000, vec![]),
    ] {
        let lines = [
            report(1, 0, 1_000),
            second,
            report(3, 10_200_000, 10_201_000),
            report(4, 10_300_000, 10_600_000),
            report(5, 23_200_000, 23_201_000),
        ];
        let requests = [asked(hit, hit + 1_000, "hit"), prompt.clone()];
        assert_eq!(
            findings(History::Past, &lines, &requests),
            found,
            "{second:?} and a hit at {hit}"
        );
    }
}

/// What a Report at an unread time can have covered, by every other reading of the record. Picked up 150 ms behind its
/// submission it was late whenever its push came, and the finding says so. At 100 ms it can have been in time. With no
/// reading of its own it was submitted ahead of Report 3, so its window ends at 10,200 at the latest, and at 10,201 where
/// Report 3 shows its push alone. Where Report 3 was picked up at 200 and pushed at 350 it gave no window itself, so Report 2
/// alone explains the hit at 10,150. Where that pick-up is the one reading of Report 3, it bounds both: neither covers a hit
/// at 12,000. As the last one it was submitted behind Report 5, so it covers nothing ahead of 13,000.
/// A judge that leaves such a Report unbounded on one side loses the finding on the hit.
#[test]
fn a_report_at_an_unread_time_covers_no_more_than_its_other_readings_and_the_next_submission_leave()
{
    let picked = |ended: u64| Line {
        ended_us: Some(ended),
        handed_us: None,
        ..report(2, 100_000, 101_000)
    };
    let nothing = Line {
        submitted_us: None,
        ended_us: None,
        handed_us: None,
        ..report(2, 100_000, 101_000)
    };
    let (early, late, back) = (
        report(3, 200_000, 500_000),
        report(4, 9_800_000, 10_100_000),
        report(5, 13_000_000, 13_001_000),
    );
    let third = |picked_up, pushed| Line {
        submitted_us: None,
        ended_us: picked_up,
        handed_us: pushed,
        ..report(3, 200_000, 201_000)
    };
    let (by_pickup, by_pickup_alone, by_push) = (
        third(Some(200_000), Some(350_000)),
        third(Some(200_000), None),
        third(None, Some(201_000)),
    );
    let last = Line {
        number: 6,
        ..nothing
    };
    let second = report(2, 100_000, 400_000);
    let unread = |number: u64| {
        format!(
            "Report {number} reached the owner at an unread time, and its bounds do not exclude a delivery in time"
        )
    };
    let excluded = |number: u64| {
        format!(
            "Report {number} reached the owner, its time is unread, and it cannot have come in time"
        )
    };
    let uncovered = || "admitted where no Report can have given a window".to_owned();
    for (between, hit, found) in [
        (
            vec![picked(250_000), late, back],
            10_050_000,
            vec![excluded(2), uncovered()],
        ),
        (
            vec![picked(200_000), late, back],
            10_050_000,
            vec![unread(2)],
        ),
        (
            vec![nothing, early, back],
            12_000_000,
            vec![unread(2), uncovered()],
        ),
        (vec![nothing, early, back], 10_150_000, vec![unread(2)]),
        (
            vec![nothing, by_pickup, late, back],
            12_000_000,
            vec![unread(2), excluded(3), uncovered()],
        ),
        (
            vec![nothing, by_pickup, late, back],
            10_150_000,
            vec![unread(2), excluded(3)],
        ),
        (
            vec![nothing, by_pickup_alone, late, back],
            12_000_000,
            vec![unread(2), unread(3), uncovered()],
        ),
        (
            vec![nothing, by_push, late, back],
            12_000_000,
            vec![unread(2), unread(3), uncovered()],
        ),
        (
            vec![second, back, last],
            11_000_000,
            vec![unread(6), uncovered()],
        ),
    ] {
        let lines = [vec![report(1, 0, 1_000)], between].concat();
        let prompt = asked(13_002_000, 13_003_000, "hit");
        let requests = [asked(hit, hit + 1_000, "hit"), prompt];
        assert_eq!(
            findings(History::Past, &lines, &requests),
            found,
            "{lines:?} and a hit at {hit}"
        );
    }
}

/// A get that waits for the first Report is answered in the microsecond of its push. A judge that asks for a push ahead of
/// the answer's microsecond finds no Report for it.
#[test]
fn an_answer_in_the_microsecond_of_the_push_is_covered() {
    let lines = [
        report(1, 0, 1_000),
        report(2, 100_000, 400_000),
        report(3, 450_000, 451_000),
    ];
    let requests = [asked(900, 1_000, "hit"), asked(452_000, 452_300, "hit")];
    assert_eq!(
        findings(History::One, &lines, &requests),
        Vec::<String>::new()
    );
}

/// Report 5 was submitted behind Report 4 and reached the owner ahead of it, so the window stands again from 12,951. A
/// judge that takes the first Report in time by its number holds the window closed until 13,000, and passes the refusal.
/// The look for a late Report right ahead of the first one in time goes by the order of submission, so it passes here
/// though Report 4 came in time as well. An unread line between the two fails it, and a Report that never came ahead of a
/// late one does not.
#[test]
fn the_return_is_the_first_push_of_a_report_in_time_and_not_the_first_submission() {
    let lines = [
        report(1, 0, 1_000),
        report(2, 100_000, 400_000),
        report(4, 12_900_000, 13_000_000),
        report(5, 12_950_000, 12_951_000),
    ];
    let served = asked(13_002_000, 13_002_300, "hit");
    let refused = asked(12_960_000, 12_960_300, "refused");
    let requests = [refused, served.clone()];
    let held = judged(History::Past, (&requests, &[]), &lines, (WINDOW, DEADLINE)).unwrap();
    assert_eq!(held.first_timely_behind, Some((5, 12_950_000, 12_951_000)));
    assert_eq!(
        findings(History::Past, &lines, &requests),
        ["refused while the window stood"]
    );
    assert!(late_right_ahead(&held, &lines, DEADLINE));
    let never_read = Line {
        handed_us: None,
        ..report(3, 12_800_000, 12_801_000)
    };
    let between = [lines[0], lines[1], never_read, lines[2], lines[3]];
    assert!(!late_right_ahead(&held, &between, DEADLINE));
    let never_came = Line {
        ended_us: None,
        handed_us: None,
        handed: false,
        ..report(3, 13_000_000, 13_001_000)
    };
    let apart = [
        lines[0],
        lines[1],
        never_came,
        report(4, 13_110_000, 13_230_000),
        report(5, 13_250_000, 13_251_000),
    ];
    let served = [asked(13_252_000, 13_252_300, "hit")];
    let held = judged(History::Past, (&served, &[]), &apart, (WINDOW, DEADLINE)).unwrap();
    assert_eq!(held.findings, Vec::<String>::new());
    assert!(late_right_ahead(&held, &apart, DEADLINE));
}

/// An acknowledged get is no pair of an act and its answer, so it is no admission behind the return either.
#[test]
fn an_acknowledged_get_is_no_recovery() {
    let (lines, requests) = past();
    let acknowledged = Asked {
        op: "get",
        ..requests[2].clone()
    };
    let requests = [requests[0].clone(), acknowledged];
    assert_eq!(
        findings(History::Past, &lines, &requests),
        [
            "answered as neither an admission nor a refusal",
            "no request is admitted behind the return"
        ]
    );
}

/// The plan chose Report 2, whose push stands at an unread time, and Report 4 is late by itself. A judge that counts the
/// late ones alone reads the one history that it asks for.
#[test]
fn a_history_of_one_late_report_holds_the_plan_s_and_no_other_that_can_have_been_late() {
    let chosen = Line {
        handed_us: None,
        ..report(2, 100_000, 400_000)
    };
    let by_itself = Line {
        release_us: None,
        ..report(4, 600_000, 750_000)
    };
    let (ahead, between) = (report(1, 0, 1_000), report(3, 450_000, 451_000));
    let back = report(5, 800_000, 801_000);
    let prompt = [asked(802_000, 802_300, "hit")];
    let unread = "Report 2 reached the owner at an unread time, and its bounds do not exclude a delivery in time";
    let other = "Report 4 is late, and the plan did not choose it";
    let lines = [ahead, chosen, between, by_itself, back];
    assert_eq!(findings(History::One, &lines, &prompt), [unread, other]);
    let lines = [ahead, by_itself, back];
    assert_eq!(findings(History::One, &lines, &prompt), [other]);
    assert_eq!(
        findings(History::Short, &lines, &prompt),
        Vec::<String>::new()
    );
}

/// The owner refuses with `refused` or `error`. An answer whose bytes fail their check is no refusal, also where the
/// window has closed, and a prompt hit behind the return does not make up for it.
#[test]
fn an_answer_that_fails_its_check_is_a_finding_in_a_closed_window_too() {
    let (lines, requests) = past();
    let neither = "answered as neither an admission nor a refusal";
    for (answer, closed, open) in [
        ("error", None, "refused while the window stood"),
        ("refused", None, "refused while the window stood"),
        ("hit-judged-error", Some(neither), neither),
        ("mismatched", Some(neither), neither),
        ("foreign", Some(neither), neither),
        ("no reply", Some(neither), neither),
    ] {
        for (at, found) in [(10_050_000, closed), (9_000_000, Some(open))] {
            let mut requests = requests.clone();
            requests.insert(1, asked(at, at + 1_000, answer));
            assert_eq!(
                findings(History::Past, &lines, &requests),
                Vec::from_iter(found),
                "{answer} at {at}"
            );
        }
    }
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
