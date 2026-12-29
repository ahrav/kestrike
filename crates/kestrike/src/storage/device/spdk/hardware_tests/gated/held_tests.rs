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
/// The plan's first held Report, counted from the load's first answer: the owner submits one each 100 ms.
const FROM: u64 = 8;

/// One gated tenure over the simulated rig under limits of [`DEADLINE_US`], with `plan`'s wrapper inside the cap
/// of its drivers, beside the load of `load_us` microseconds, whose end asks the stop. The wrapper and the load
/// stamp with the boot clock, which the tenure serves by.
fn served(plan: Plan, load_us: u64) -> (Vec<Asked>, Vec<Line>, Tenured) {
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
    (asked, kept.lines(), tenured)
}

fn history(history: History, run: Held, load_us: u64) -> (Judged, String) {
    let plan = Plan::new(FROM, EACH_US, run).unwrap();
    let (asked, lines, tenured) = served(plan, load_us);
    let judged = judged(history, &asked, &lines, (WINDOW_US, DEADLINE_US))
        .unwrap_or_else(|why| panic!("{why}: {lines:?} {tenured:?}"));
    let text = format!(
        "{}{} requests, {tenured:?}",
        stated(&judged, &lines, DEADLINE_US),
        asked.len()
    );
    (judged, text)
}

/// The simulated twin of the first history: one Report held 300 ms under a deadline of 100 ms.
#[test]
fn one_report_held_past_its_deadline_refuses_and_keeps_no_request() {
    let (judged, text) = history(History::One, Held::One, 3_000_000);
    assert!(judged.findings.is_empty(), "{text}");
    assert_eq!(judged.late.len(), 1, "{text}");
    assert_eq!(judged.first_refusal, None, "{text}");
}

/// The simulated twin of the second history: a run of late Reports that ends 9.5 s after the last Report in
/// time, half a second before the computed end. An owner whose window is 9 s keeps one request for that half
/// second.
#[test]
fn a_run_of_late_reports_that_ends_before_the_window_s_end_refuses_and_keeps_no_request() {
    let (judged, text) = history(History::Short, Held::Until(9_500_000), 12_500_000);
    assert!(judged.findings.is_empty(), "{text}");
    assert!(judged.late.len() > 1, "{text}");
    let (_, _, delivered) = judged.returned.expect(&text);
    assert!(delivered >= judged.base_us + 9_500_000, "{text}");
    assert_eq!(judged.first_refusal, None, "{text}");
}

/// The simulated twin of the third history: a run of late Reports that ends 13 s after the last Report in time.
/// Each held Report answers 300 ms late, so a late reply reaches the owner in each third of a second of the
/// three seconds after the computed end, and an owner that renewed on one would admit there.
#[test]
fn a_run_of_late_reports_past_the_window_s_end_admits_nothing_there_and_serves_again_on_a_report_in_time()
 {
    let (judged, text) = history(History::Past, Held::Until(13_000_000), 16_000_000);
    assert!(judged.findings.is_empty(), "{text}");
    let (number, _, delivered) = judged.returned.expect(&text);
    assert!(delivered >= judged.end_us + 2_900_000, "{text}");
    assert!(judged.late.contains(&(number - 1)), "{text}");
    let (_, last) = judged.last_admission.expect(&text);
    assert!(last < judged.end_us + super::held::ROAD_US, "{text}");
    let (_, first) = judged.first_behind.expect(&text);
    assert!(
        first > delivered && first - delivered <= DEADLINE_US,
        "{text}"
    );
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
        answer: answer.to_owned(),
        status: None,
    }
}

/// A history past the end, worked by hand: the base is Report 1's submission at 0, so the computed end is
/// 10,000,000; Report 4 returns at 13,001,000.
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
    let judged = judged(history, requests, lines, (WINDOW, DEADLINE)).unwrap();
    (judged.findings.iter())
        .map(|finding| finding.split(':').next().unwrap().to_owned())
        .collect()
}

/// Rejects a judge that takes the end from the owner or from the first late Report's submission (the end would
/// read 10,100,000 and the admission of 10,050,000 would pass), and one that passes an answer on a late reply.
#[test]
fn the_judge_of_a_history_past_the_end_finds_an_admission_between_the_computed_end_and_the_return()
{
    let (lines, requests) = past();
    let held = judged(History::Past, &requests, &lines, (WINDOW, DEADLINE)).unwrap();
    assert_eq!(held.findings, Vec::<String>::new());
    assert_eq!((held.base_us, held.end_us), (0, 10_000_000));
    assert_eq!(held.late, [2, 3]);
    assert_eq!(held.returned, Some((4, 13_000_000, 13_001_000)));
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
        assert_eq!(findings(History::Past, &lines, &requests), [behind]);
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

/// Rejects a judge of the first two histories that reads a request kept through a closed window as served: an
/// owner whose window is 9 s keeps the request of 9,000,000 until the Report in time of 9,500,000.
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
    let none = judged(History::One, &served, &early, (WINDOW, DEADLINE));
    assert_eq!(none.unwrap_err(), "the record holds no late Report");
}
