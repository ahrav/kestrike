//! P3 READ-BACK: every acknowledged steady fill is read back once behind the steady phase and
//! compared as a hit, and the closing line's `read_back` is their count. A read-back whose bytes
//! differ, that misses, is refused or fails ends the run with a failed line of the phase
//! `read_back`. The control runs the driver compiled beside a comparison that is a constant false
//! and shows the check fire.

use super::support_tests::{Asked, Case, Change, POPULATION, Rig, differences, drive, stops_at};
use super::{Cause, Decision, Phase, Stop, planted_compare_tests};

/// The steady requests that miss, in the tape's order: each reads a key above the loaded ones.
fn misses(case: &Case) -> Vec<Asked> {
    let missed = |asked: &&Asked| asked.key >= POPULATION;
    case.steady.iter().filter(missed).copied().collect()
}

#[test]
fn every_acknowledged_steady_fill_is_read_back_once_and_the_closing_line_counts_them() {
    let case = Case::new();
    let misses = misses(&case);
    assert!(misses.len() >= 3, "the tape holds misses: {misses:?}");
    // The second fill is refused, so it is a row and no acknowledged fill.
    let refused = misses[1].key;
    let mut rig = Rig::put(refused, 0, Change::To(Decision::Refused));
    let (file, ended) = case.run(&mut rig, drive);
    assert!(ended.is_ok(), "{ended:?}");
    let (steady, saturation) = (file.span("steady"), file.span("saturation"));
    let fills = |outcome: &str| {
        let rows = steady.rows.iter();
        let fills = rows.filter(|row| row.op == "fill" && row.outcome == outcome);
        fills.map(|row| row.key).collect::<Vec<u64>>()
    };
    let acked: Vec<u64> = misses.iter().map(|asked| asked.key).collect();
    let acked: Vec<u64> = acked.into_iter().filter(|key| *key != refused).collect();
    assert_eq!(
        (fills("acked"), fills("refused")),
        (acked.clone(), vec![refused])
    );
    // The GETs between the steady phase's end and the saturation phase's begin are the read-backs.
    let behind_steady = steady.end_us.expect("the phase closed")..saturation.begin_us;
    let read_back = rig.gets.iter();
    let read_back = read_back.filter(|(at_us, _)| behind_steady.contains(at_us));
    let read_back: Vec<u64> = read_back.map(|(_, key)| *key).collect();
    assert_eq!(read_back, acked, "one read-back for each acknowledged fill");
    // The refused fill is a fill row that `fills` leaves out, and a miss that is not read back.
    let fill_rows = case.load.len() + misses.len();
    let [_, _, fills, counted] = file.closed();
    assert_eq!((fills, counted), (fill_rows as u64 - 1, acked.len() as u64));
}

#[test]
fn a_read_back_that_differs_misses_is_refused_or_fails_ends_the_run_behind_the_steady_phase() {
    let case = Case::new();
    let (clean, _) = case.run(&mut Rig::default(), drive);
    let asked = misses(&case)[0];
    let ahead = clean.line_of("saturation", 0) - 1;
    let differ = differences(&asked).map(|(change, offset)| {
        let why = format!("\"why\":\"differs\",\"offset\":{offset}");
        (change, Cause::Differs(offset as u64), why)
    });
    let unread = [
        (Decision::Miss, Cause::Miss, "miss"),
        (Decision::Refused, Cause::Refused, "refused"),
        (Decision::Failed, Cause::Error, "error"),
    ]
    .map(|(to, cause, why)| {
        let why = format!("\"why\":\"{why}\",\"offset\":null");
        (Change::To(to), cause, why)
    });
    for (change, cause, why) in differ.into_iter().chain(unread) {
        // The key's first GET is the steady request that missed, and its second the read-back.
        let mut rig = Rig::get(asked.key, 1, change.clone());
        let (file, ended) = case.run(&mut rig, drive);
        let stopped = matches!(
            ended,
            Err(Stop::Failed { phase: Phase::ReadBack, key, cause: found })
                if key == asked.key && found == cause
        );
        assert!(stopped, "{change:?}: {ended:?}");
        let key = asked.key;
        let failed = format!("{{\"failed\":{{\"phase\":\"read_back\",\"key\":{key},{why}}}}}");
        // The steady phase closed whole ahead of the failed line, and no saturation phase opened.
        let lines: Vec<&str> = file.lines.iter().map(String::as_str).collect();
        let mut expected: Vec<&str> = clean.lines[..ahead].iter().map(String::as_str).collect();
        expected.push(&failed);
        assert_eq!(lines, expected, "{change:?}");
    }
}

/// Plants the read-back's comparison replaced by a constant false: the driver takes the wrong
/// byte of the read-back as the key's content and closes the file.
#[test]
#[should_panic(expected = "the file closes where a failed line of phase read_back is due")]
fn control_a_read_back_whose_comparison_is_a_constant_false_fails_the_stop_check() {
    let case = Case::new();
    let asked = misses(&case)[0];
    let mut rig = Rig::get(asked.key, 1, Change::Flip(1));
    let (planted, _) = case.run(&mut rig, planted_compare_tests::drive);
    assert_eq!(rig.changed, 1, "the wrong byte reached the driver");
    stops_at(&planted, "read_back", asked.key, 1);
}
